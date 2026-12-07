<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Low bridges become level road

Maintainer decision, 2026-12-07, after the in-game check of the bridge choice (PR #46):

> if the bridge is less than 10 meter above the crossing road, the height of the higher graded road wins and the
> bridge is replaced by a crossing, terrain is flattened to handle this.

Answers to the follow-up questions:

- the limit is **10 m**;
- a bridge with **nothing underneath** in the data (no road, no water, no gap of 10 m or more) is **plain road**
  as well, its junctions ordinary T or X crossings, the terrain flattened (bridge 245085906, Aschauerweiherstraße,
  and the cycle-path bridge 1090781260 beside it);
- **water keeps the bridge** (stream, river, canal, ditch, drain, water area), whatever its height: today's rules
  (model, embankment around a model, curve chain, panels);
- where an overpass becomes a level crossing, **the ramp that brought the lower road up to the upper road is not
  needed** any more and is dropped.

## What "above" means

The deck's height is the bridge line: the straight line between the original ground at the bridge's two ends
(`bridge_height`). A road below is measured at the crossing: bridge line there minus the original ground of the
road below there. A bridge with nothing below is measured against the lowest original ground under it (the deep
gaps, today [`crate::dips::BRIDGE_DIP_M`]; for bridges the limit becomes `LEVEL_MAX_M` = 10 m).

## Task A: low bridges are plain road, low overpasses level crossings

1. `bridgekind`: new `pub const LEVEL_MAX_M: f64 = 10.0`. `deep_gaps` measures against it (the dips keep
   `BRIDGE_DIP_M`).
2. Graph step before the bridges are fitted (next to `open_underpasses` in `generate.rs`):
   `roadnet::level_low_crossings(graph, ground, in_water/water lines) -> (RoadGraph, Vec<Levelled>)`. For each
   over-crossing of a bridge over a road (`over_crossings`): if the bridge has no water under it and the bridge
   line at the crossing stands less than `LEVEL_MAX_M` above the lower road's original ground, both stretches get
   a shared new node at the crossing point (split there; ids follow the existing split naming), so the roads meet
   in an ordinary junction. A bridge left with no road below, no water and no deep gap then takes rule 2.
3. `choose_part`: when nothing is underneath (`underneath(site)` is `None`), the bridge is an embankment (plain road
   held to the bridge line, terrain flattened) **before** a whole-bridge model is tried; rule 1 is only for a bridge
   with water or a deep gap under it.
4. The junction at a levelled crossing is solved like any junction: the higher-ranked road keeps its height.
5. Report: an information finding `bridge_levelled` naming the bridge, the road below and the height, at the
   crossing; the troubleshooting page and getting-started describe the rule; CHANGELOG.

## Task B: the ramps of a levelled overpass are dropped

OSM `highway=*_link` ways are kept as a flag on the road (`link`). After Task A's step, a chain of link stretches
whose two ends are on the two roads of one levelled crossing (or their chains), within 300 m of the crossing, is
removed. Finding `ramp_dropped`.

## Check

Berchtesgaden 2048 build against main (counts per kind, violations), the in-game check of sites 1 (245085906),
3 (258387240 over the underpass track) and every levelled crossing.
