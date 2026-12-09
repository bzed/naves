<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Low bridges over small streams become a fill with a culvert

Maintainer decision, 2026-12-07, after PR #47 (low bridges become level road, water keeps the bridge):

> if its a small stream and the bridge is less than 6m high, we can fill the terrain and add culverts.

Today (PR #47) water under a bridge keeps the bridge whatever its height. This task makes an exception for small
streams under low bridges.

## Background

- The catalog already reads the concrete pipe (`catalog::Pipe`, `PieceCatalog::pipe()`): 2.63 m across, 3.13 m long
  on its collision geometry. Nothing uses it today.
- A culvert rule existed once and was dropped (design `2026-11-16-bridges-and-terrain-design.md`, "No culvert"): a
  game check showed that a pipe under a road fill was invisible, because the terrain kept a flat bench beside the road
  and covered both pipe ends. This task must therefore shape the ground at both pipe mouths; a pipe that is buried at
  either end is a failed culvert.
- The water plan (`2026-12-05-naves-water.md`, Task 7, behind `WATER_ENABLED`) wants culverts for untagged road–stream
  crossings later. This task builds the culvert placement it can reuse; it does not need the water stage.

## The rule

A bridge is a **culvert** (new `BridgeKind::Culvert`) instead of a bridge when all of these hold:

- what is underneath is only water lines of kind `stream`, `ditch` or `drain` (`WaterKind`), each at most
  `CULVERT_WATER_MAX_M` wide (2.5 m, below the pipe's 2.63 m; the default width of these kinds is 2 m);
- no water area under it (`in_water`: lakes, riverbanks, ponds), no river or canal, no road below, no deep gap other
  than the stream's own crossing;
- the bridge line stands less than `CULVERT_MAX_M` = 6 m above the original ground of the stream at the crossing;
- the bridge line stands at least the pipe's diameter plus `COVER_M` (0.5 m) above that ground, so the pipe
  fits under the road. A lower bridge keeps today's rules.

Then:

1. The road is plain road on an embankment held to the bridge line (as `BridgeKind::Embankment`), with the ground
   filled up to it.
2. Pipes are laid along the stream at the crossing, axis on the stream line's heading, the pipe's bottom at the
   stream's original ground, as many end to end as cover the fill's footprint across the stream: road width plus the
   fill slope on both sides (height × the side slope run of the earthworks), rounded up to whole pipes. No scaling.
3. ~~The ground at both mouths is cut to the pipe's bottom over the pipe's width plus 0.5 m on each side, for at least
   `MOUTH_M` (proposed 3 m) out from the pipe end, then graded back to the original stream ground. This is what failed
   before; the earthworks must not fill the mouths back in (the fill's toe stops at the mouth channel).~~ (Removed, see the end.)
4. Information finding `bridge_culverted`: bridge id, the stream, the height and the number of pipes, at the crossing.

## Tasks

- **A: the choice.** `bridgekind`: `CULVERT_MAX_M`, `CULVERT_WATER_MAX_M`, `COVER_M`; `BridgeSite` gets the water
  kinds and widths under the bridge (today only the crossing intervals); `choose_part` tries the culvert before
  `whole_bridge` when the conditions hold and the catalog has a pipe. Tests: 4 m over a 2 m stream → culvert; 7 m →
  bridge; a river → bridge; a stream inside a water area → bridge; 2 m over a stream (pipe does not fit) → bridge.
- **B: the pipes and the ground.** Place the pipe objects (world objects like the bridge parts, with the pipe's
  `axis_x` and `bottom`), and the mouth channels as ground edits that the dips/earthworks stage keeps. Tests on a
  synthetic heightmap: both mouths at the pipe's bottom, the road over the pipe at least `COVER_M` above its top.
- **C: report, docs, CHANGELOG.** `bridge_culverted` in `Rule::ALL`, the MCP rule list, troubleshooting and
  getting-started.

## Check

Berchtesgaden 2048 build against main (bridge kinds, findings), then the in-game check of every culvert site: both
pipe ends visible from the stream side, the stream bed continuous through the pipe, the road over it drivable with no
bump.

## Decided (maintainer, 2026-12-07)

1. ~~A bridge too low for the pipe (less than the pipe's 2.63 m + `COVER_M` 0.5 m above the stream) keeps the bridge.~~ (Replaced, see the end.)
2. "Small stream": `stream`, `ditch` or `drain` at most `CULVERT_WATER_MAX_M` = 2.5 m wide by its `width` tag, or
   without a width tag (2 m assumed).

## Changed after the first map build (2026-12-07)

A map build of Berchtesgaden gave no culverts: the elevation data has no stream beds, so all 34 bridges over small
streams stand only -0.9 to 1.0 m above the stream, below the 3.13 m that the full pipe plus cover needs. The
maintainer decided:

> we don't need to cut the bed for a pipe. pipe can be scaled down as needed (should not be smaller than the stream's width). pipe can be "stuck" into the terrain on both sides, no need to be able to pass through it.

The rule is now: the same conditions as above, except that there is **no lower height limit** (the "at least the
pipe's diameter plus `COVER_M`" condition is gone; negative and zero heights are culverts too). For each crossing:

- pipe diameter `d = clamp(height - COVER_M, lower = the stream's width, upper = pipe.diameter)`; scale
  `s = d / pipe.diameter`, uniform (the pipe gets shorter too: length `pipe.length * s`);
- the pipe's top lies `COVER_M` under the bridge line at the crossing, but never above where it would rest on the
  stream's ground: `bottom = min(ground, line - COVER_M - d)`, `line = ground + height`;
- count = ceil(footprint / (pipe.length * s)), at least 1;
- `CulvertCrossing` carries `scale` and `bottom`; the pipe object has that scale and its model origin at
  `bottom - pipe.bottom * s`.

**Pipe only on a fill** (maintainer, 2026-12-08): the elevation data has no stream beds, so at almost every site the
road lies within a few decimetres of the ground and the pipe would lie about 2.5 m deep under flat ground. A crossing
gets pipes only where the pipe's top stands at least `PIPE_SHOW_M` = 0.3 m above the stream's ground (`bottom + d >=
ground + PIPE_SHOW_M`), also after `culvert::crossing_pipes` has lowered a pipe under a road built below the line.
Otherwise the bridge is still the fill (`BridgeKind::Culvert`, possibly with no crossings), the road crosses the
stream on the ground, and `bridge_culverted` says that no pipe was placed.

~~Mouths: item 3 of "Then" (the channels cut at both pipe ends), `MOUTH_M`, `MOUTH_SIDE_M`, `ROW_CAP_SLACK_M`,
`open_mouths`~~ are removed. The road is plain road on an embankment held to the bridge line; the terrain is not cut
for the pipe, and a pipe may be buried at its ends. The "a pipe that is buried at either end is a failed culvert"
background and Task B's mouth channels no longer apply.
