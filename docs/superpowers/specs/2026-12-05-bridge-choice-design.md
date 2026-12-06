<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# What an OpenStreetMap bridge is built from (revision)

Date: 2026-12-05. Status: draft, waiting for the maintainer's approval.

Revises the table of `crates/naves-core/src/bridgekind.rs` (`choose`), which came from
`2026-11-16-bridges-and-terrain-design.md`. Dip bridges (`dips.rs`), bridge replacements (`edits/objects.toml`) and
tunnels do not change.

## Why

In the Berchtesgaden build (terrain size 2048), 76 of 84 OpenStreetMap bridges are grids of scaled concrete panels.
5 are plain road and 3 are bridge models. 50 of the panel bridges are shorter than 11 m. Most become panels because
of the rule that a bridge must be at least two thirds (`MODEL_FILL`) of a model's length. Since PR #45 the
maintainer's rule is: bridges are never scaled, and a model whose ends lie in or under the terrain is fine
(memory: bridges-not-scaled). Most short bridges can therefore take a real model laid at its own size across the
gap.

The maintainer's order for the rest (2026-12-05): an embankment where possible, an embankment combined with straight
models, and panels only where neither works. A stream counts as something underneath.

## The new table

For each OpenStreetMap bridge (`BridgeSite`), the first rule that fits decides:

0. **Short crossing: unchanged.** A bridge of at most `FILL_MAX_M` (3 m) is plain road on the terrain, as today,
   also over a stream (a culvert-sized crossing). Over a road it is still a panel grid (rule 4).
1. **One model across the whole bridge.** The models of `bridge_for` for the road's family, shortest first: the
   shortest model at least as long as the bridge. Where no model is that long, a chain of the longest model, as
   today. Then, as today, the model must have room for its growth (`place`, `GROW_KEEP_M`), must keep the road under
   its deck within the sideways limit (`GROW_SIDEWAYS_M`, see the revision below) and must keep to the post rule
   (`posts_reach`), and must let the roads below pass (`over_roads`, `bridgefit`). If a model fails a check, the next
   model is tried, as today for the post rule. **New: `MODEL_FILL` goes.** A model may be any amount longer than its
   bridge. The extra length grows into the road at both ends, and the ends lie in or under the banks.

   **Revision 2026-12-06 (the maintainer's decision after the Berchtesgaden build).** The 5° turn limit for a
   model's growth (`GROW_TURN_MAX_DEG`) is replaced by a sideways limit. A model's deck is laid straight on the chord
   between the ends of the road it spans, and its ends may lie in the banks, so what matters is how far the road
   line strays sideways from that deck, not how much it turns: a model laid from `start` to `start + part` is accepted
   where every point of the road between them, sampled every `GROUND_STEP_M` plus both ends, lies within
   `GROW_SIDEWAYS_M` (2 m, the value of `BRIDGE_STRAIGHT_M`) of the chord. The room beyond a bridge's ends is the
   neighbour's length less `GROW_KEEP_M`, whatever its turns; a part whose own placement would leave the road is also
   tried with all of its growth at one end; and `Fallback::ModelBends` becomes `ModelStrays { model, m }` ("would
   leave the road by X m"). The turn limit stays for the room a dip bridge's span may reach, as `SPAN_TURN_MAX_DEG`.
   Why: in the Berchtesgaden build 60 of 84 bridges were panel grids, most of them under 20 m, and their 19.7 m to
   25 m model had "no room along the straight road" only because the road bends by more than 5° at their ends.
2. **Embankment.** Where rule 1 finds no model and **nothing is underneath** (see below), the bridge is built as
   road on an embankment (`BridgeKind::Embankment`, new): plain road pieces, held to the **bridge line** (see
   *Heights*). The dips stage then fills the ground up to the road (`DipAction::Fill`), which makes the embankment.
   A gap deeper than `BRIDGE_DIP_M` (8 m) under the bridge line counts as something underneath, so it gets rule 3
   instead and never an earth dam of more than 8 m.
3. **Embankment with models over the crossing.** Where rule 1 finds no model and something **is** underneath, only
   the **crossing interval** (see below) is bridged:
   - a. **One straight model** at its own size that covers the interval. The rest of the bridge becomes road
     (embankment, as in rule 2), fitted up to the model's ports the way the approach of a shifted model is fitted
     today (`fit_approach`). This is the existing "model shorter than its bridge" placement (`part_start_m`), with
     the part placed over the interval instead of over the whole bridge. Room, sideways stray, posts and roads below
     are checked as in rule 1, but along the interval's line, and the room may reach into the road beyond the bridge.
   - b. **A chain of straight models along the curve** where no single model fits because the line turns. The models
     are laid chord by chord along the bridge's line, each at its own size. Each joint turns by at most
     `CHAIN_JOINT_MAX_DEG` (new, proposed 7.5°), and at a joint the next model starts at the previous model's end
     port, turned. The decks overlap at the outer edge and leave a wedge open at the inner edge, which is narrow at
     7.5° (0.5 m over a 7.6 m deck). Every model must lie within `BRIDGE_STRAIGHT_M` (2 m) of the line. Models of
     `UNCHAINED_MODELS` are not chained. The chain covers the interval, and the rest becomes road as in a. A chain
     has at most `MAX_CURVE_CHAIN` (new, proposed 4) models. A curve chain is only used over water and deep gaps,
     **never over a road below**: `bridgefit` measures openings along one straight line, so a curve over a road gets
     panels (rule 4).
4. **Panels, at their own size.** Where neither 3a nor 3b fits (a tight curve right over a road or a stream, or a
   crossing with no straight room), the bridge is a panel grid as today, but **unscaled** (scale 1, a 3 m × 6 m
   panel):
   - along: `ceil(length / 3 m)` steps, laid chord by chord along the line as today, the grid centred on the bridge.
     The ends reach past the bridge by up to 1.5 m into the banks.
   - across: the fewest panels whose width is **at least** the road's piece width. The grid is never narrower than
     the road, so `BRIDGE_NARROWER_M` no longer applies to panels.
   - `PANEL_SCALE_MIN`, `PANEL_SCALE_MAX` and the scale search of `panel_grid` go. Over a road below, the grid still
     grows into the road beside it as far as the road needs (`lengthened_grid`, `GRID_GROW_MAX_M`).

   Without panels in the install, the bridge is plain road (`Fallback::NoParts`), as today.

### What counts as underneath

A bridge has something underneath when any of these lies under its line:
- a road below (`BridgeSite::below`, as today);
- a water line that crosses the bridge's line. These are the lines of `features::bridge_water_lines` (below);
- a lake or other water area (`validate::in_water` with `WATER_PRIORITY` polygons) at any point of its line, sampled
  every `GROUND_STEP_M`;
- a deep gap: the bridge line (see *Heights*) stands more than `BRIDGE_DIP_M` above the original ground.

The water lines for bridges and dips are a new, wider set, `features::bridge_water_lines`. It contains `stream`,
`river`, `canal`, **`ditch` and `drain`**, each with its waterway type and its `width=*`. `water_lines` stays as it
is, because road planning (`plan_roads_with`, `reroute`) uses it to limit stream crossings and must not change.
The dips stage switches to the wider set, so a dip over a ditch is reported, not filled, which matches this decision.

Railways are not built yet. When the rail stage comes, it adds its lines here, as the rail-and-water design already
plans for roads.

### The crossing interval

The interval is the stretch of the bridge's line (in metres from its start) that a part must cover:
- a road below: the interval `bridgefit` already computes (the road's width at its crossing angle plus the
  clearance), the part placed so that the road passes its opening, as today;
- a water line: the crossing point ± half the water's width plus `WATER_MARGIN_M` (new, proposed 1 m). The water's
  width is OSM `width=*` where it can be read as metres, else `WATER_WIDTH_DEFAULT` (new, proposed: stream, ditch,
  drain 2 m; canal 6 m; river 10 m);
- a water area: from the first to the last sample in the water, ± `WATER_MARGIN_M`;
- a deep gap: from the first to the last sample where the bridge line stands more than `BRIDGE_DIP_M` above the
  ground.

Several intervals on one bridge are joined into one, from the first start to the last end. A single bridge crossing
two things is covered by one part.

## Heights

Without a change, the road around a model or on an embankment would follow the ground down into the gap, because
the height solve holds a road to the ground under it, and a deck to the ground at its two ends (`profile.rs`,
`Chain::deck`).

- **The bridge line** is the straight line in height between the original ground at the OpenStreetMap bridge's two
  ends (the ends before any growth), interpolated along the bridge.
- Road pieces of an embankment (rule 2, and the road parts of rule 3) are held to the bridge line instead of the
  ground under them.
- A model of rule 3 (a or b) has its deck held to the bridge line at its two ends instead of the ground there. The
  post rule (`posts_reach`) measures the posts against the bridge line too.
- Models of rule 1 and dip bridges keep today's hold to the ground at their ends: their ends lie on the banks.

So that the dips stage fills the road parts, rule 3 splits the bridge stretch into road, bridge and road stretches:
`<id>/before`, `<id>` (the part over the interval), `<id>/after`. The ids follow the scheme of `with_bridge_spans`.
The road stretches are not `bridge`, carry a mark that they are held to the bridge line, and `find_dips` handles
them like any road. A rule 2 bridge stays one stretch with `bridge = false` and the same mark. `report.json` keeps
reporting the bridge under the original stretch id.

## Data and code

- `BridgeSite` gains `crossings: Vec<(f64, f64)>`, the crossing intervals from water and deep gaps, measured along
  the line from the bridge's start. `fit_bridges` gets the bridge water lines and the water test from
  `generate.rs`, which reads the OSM ways (`generate.rs:349`) before `fit_bridges` is called (`generate.rs:620`).
- A new `BridgeKind::Embankment` (rule 2) replaces `Fill` for a bridge that is not short. `BridgeKind::Model` keeps `{model, count}` for straight models and chains on a straight line. The curve chain of 3b
  is a new kind, `BridgeKind::Curve { model, count }`, whose part poses come from the line (like panels, chord by
  chord). Both kinds keep `Choice::grown`, `slid` and `part_start_m`, and the curve kind reports its joint turns.
- `Fallback` gains the reasons a report needs: `NoModelFits` (rule 2 and 3), `CurveChain` (rule 3b) and `PanelsOverCrossing { why }` (rule 4, with the reason 3a and 3b failed).
  `ModelNoRoom`, `ModelStrays` (was `ModelBends`) and `ModelBlocksRoad` stay for the models tried.
- `report.json` `bridges[]` shows the new kinds and reasons in the same fields as today (`kind`, `built_from`,
  `fallback`). The manual's bridge table (`docs/manual/src/getting-started.md`, about lines 595–640) is rewritten for
  the new table, and `CHANGELOG.md` gets a "Changed" line.
- `roadplace.rs` `place_bridge` lays the curve kind (new code, the chord-by-chord pose logic of `place_panels` with
  model ports), and `place_panels` lays scale-1 grids with the reach into the banks.

## Tests

Test first, through `bridgekind::choose` and `fit_bridges` (`crates/naves-core/tests/bridgekind.rs`,
`bridge_over_road.rs`) and through placement (`crates/naves-export/tests/bridge_objects.rs`):
- a 6 m straight bridge with room gets the shortest model, grown into both ends (it was panels);
- a 6 m bridge without straight room and with nothing underneath is a fill;
- the same bridge over a stream gets one model over the stream's interval, with road before and after;
- a curved 30 m bridge over a stream (turn 20°) gets a curve chain whose joints turn by ≤ 7.5°;
- a tight curve over a road gets panels at scale 1, at least as wide as the road and covering the bridge;
- `ditch` and `drain` are bridge water lines, and a dip over a ditch is reported, not filled; `water_lines` (road
  planning) is unchanged;
- a 20 m curved bridge over a 12 m deep dry gap is not an embankment: it gets a model or panels over the deep part;
- an embankment and the road around a rule 3 model are held to the bridge line, not the ground of the gap
  (a heights test: the road at the middle of the bridge is within 0.5 m of the bridge line);
- the existing cases keep their kinds where the table does not change them (long straight bridges, roads below).

## Checking the result

- Rebuild the Berchtesgaden example (2048) and compare the counts in `report.json` with today's (76 panels, 5 fill,
  3 models). Expected: most short bridges become models, and panels become rare. The numbers go into the PR.
- In the game, with `tools/ingame-check`, check at least one site of each kind: a short model grown into its banks,
  an embankment, a model over a stream with road around it, a curve chain and a panel grid. Each must be drivable
  from road to bridge to road.

## Out of scope

- Culverts (`misc_concretepipe`, 3 m long, 2.46 m wide) under an embankment over a stream. They are a possible later
  way to put more streams under an embankment instead of a model.
- Water itself (rivers carved into the terrain): the rail-and-water design.
- Bridges laid by hand (`objects.toml`), dip bridges.

## Open points for the maintainer

- The proposed constants: `CHAIN_JOINT_MAX_DEG` 7.5°, `MAX_CURVE_CHAIN` 4, `WATER_MARGIN_M` 1 m, and the default
  water widths.
- An embankment is at most `BRIDGE_DIP_M` (8 m) high; deeper gaps get a model or panels.
- A curve chain is not used over a road below (panels there).
- Rule 0 keeps bridges of at most 3 m as plain road even over a stream.
