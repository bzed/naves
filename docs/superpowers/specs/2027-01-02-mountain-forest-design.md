<!--
SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Mountain forest: heights and slopes from the data

Issues #136 (trees and mountain pine too high, pines on high ridges) and #142 (steep woods empty, forest floor on
cliffs). Glaciers, rock materials, the new mountain pine model and the rock colour (#137, #138, #139, #150) have
designs of their own.

## Why

Without a tree cover file the heights of the alpine profile decide: trees to 2000 m, mountain pine from 2000 to
2300 m. The places of a map differ: at the northern edge of the Alps the wood ends near 1750 m, and the pine grows
beside and between the last trees, not above them. The project has the data to see this in every case: OpenStreetMap
areas and the land cover. And no tree stands above 45°, although real woods hardly thin up to 55°.

## 1. The tree line comes from the best source there is

In this order, the first that gives a line:

1. `[[vegetation.band]]` of the project: as it is.
2. The tree cover files: as today (`tree_limit_m`).
3. **New: the drawn wood.** The forest outline (OpenStreetMap and land cover, as the ground was decided), without the
   cells that OpenStreetMap draws as scrub, goes through the same search as the tree cover: of the steps of 50 m real
   height with at least 5 ha of ground, the top of the highest with wood on at least 10 % of it. The same safeguards
   count: two such steps without wood above it, and not more than 400 m below the line of the profile, so that bare
   pastures on a low hill make no tree line.
4. The profile's constant.

The search is one function over "ground, wood" cells that sources 2 and 3 both feed. `with_tree_line` moves the bands.
The report names the line and its source (`tree_line_m`, `tree_line_from`: `bands`, `tree_cover`, `drawn_wood`,
`profile`). A build with the alpine profile, ground above the line and no tree cover file says in its warnings that
`naves treecover fetch` gives the measured density.

## 2. Mountain pine grows where it is drawn

Only for the alpine profile, on a map that has a tree line from source 2 or 3, or ground above the constant. On a map
with the constant the belt keeps its depth and cover, and the rules for grass, crests and rock hold.

- **Drawn scrub at mountain height is mountain pine:** scrub cells (OpenStreetMap `natural=scrub`, and shrubs of the
  land cover) from 500 m below the tree line up are planted as closed thickets of the belt's own plants, with clear edges
  and narrow gaps, instead of ordinary scrub. Below that it stays ordinary scrub. The lowest 100 m mix by a roll of
  the place, as two bands do. A thicket is as dense on a slope as on flat ground: halved from 35° on, a quarter of the
  drawn scrub would be open.
- **Between the last trees:** in the upper 300 m of the wood, patches of mountain pine stand in the gaps; their share
  of the ground rises from 0 to 30 % at the line. Trees thin out there as today. The gaps are those of the noise that
  thins the trees, so a dense stand has none.
- **Above the line:** where the map has drawn scrub (at least 5 ha real within 300 m of the line), only that is
  pine. Without it the assumed belt of 150 m stays, but on grass ground only, never on rock, scree or moss.
- **No thicket on a crest:** a place more than 10 m (real) above the mean of its surroundings of 120 m (real) to every
  side has none, unless scrub is drawn there.
- **Above the belt**, on grass: single low pines, at most 2 per hectare, in hollows only (below the mean of the
  surroundings).
- Where a tree cover file with low growth measures the belt, its cover decides as today, on drawn scrub too; the rules
  for crests and rock hold as well.

**No tall tree on `bare_rock` and `scree`** (OpenStreetMap) from 300 m below the tree line up: no fill plants one
there, whatever the land cover says. That includes mapped single trees and rows and the small trees of the belt.

## 3. Woods on steep slopes

- Forest, edge and undergrowth grow up to 60° of the built slope instead of 45°. Where the cover is measured, it
  alone decides the density. Without a measurement the density is full to 40° and falls evenly to a quarter at 60°.
  The data measures the trees of the forest only, so its edge and the undergrowth thin with the slope everywhere.
- Above 45° no tree of size 3 stands.
- A `[[fill]]` of the project keeps the limits that it sets; `max_slope_deg` keeps its default of 45 there.
- A tree's foot is hidden: the sink is 0.3 m times the slope (rise over run), which hides the foot of a trunk of 0.3 m
  radius on every slope, also at 60°, checked by a test. Thicker trunks are those of size 3.

## 4. Rock on cliffs

After the forest floor is painted, a cell of forest, grass, meadow or scrub whose built slope, averaged over about
12 m, is above a limit becomes rock. The limit wanders between 40° and 50° with a seeded noise of 30 m (map), so that
the change is irregular and flatter ledges keep their floor. Cells that the user painted, beds, roads, lots and
settlement ground stay. The forest outline does not change, so the trees of section 3 stand on that rock; ferns,
cones and other things of the forest floor do not. Mountain pine on drawn scrub stands on it up to 45°. Rock is a class that most mountain tiles have already; the report's
count of merged classes must not rise by more than a tenth.

## Measures

On Berchtesgaden, with and without `examples/berchtesgaden/treecover`, and on Gran Canaria (dry profile, where
sections 1.3, 3 and 4 act):

| figure | now | wanted |
|---|---|---|
| tree line without tree cover file, real | 2000 m | 1700 to 1850 m |
| plants between 2000 and 2300 m, real | 290,602 | below 30,000 |
| share of drawn mountain scrub that is pine thicket | near 0 | above 80 % |
| pines on crests without drawn scrub | not counted | 0 |
| tall trees on drawn rock and scree near the line | not counted | 0 |
| trees per ha of woodland, 45° to 50° / 50° to 60° | 30 / 8 | above 130 / above 60 |
| forest, grass or scrub cells above 50° | not counted | 0 |
| all plants of the map | 977,356 | not above 1,150,000 |

And the table of #136 (ground share by 100 m of real height), made from the built map beside the one from the data.

## Order

1. Section 1. 2. Section 2. 3. Sections 3 and 4. Each is one or more commits with tests, the manual and the changelog.
