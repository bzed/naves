<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Vegetation

> **Not switched on yet.** The vegetation stage is built, but it is off in this version (`VEGETATION_ENABLED` is
> `false` in the code): a build places no trees, bushes or hedges, and the objects, ground classes, terrain and
> report keys it makes are what they were without the stage (a test pins a digest of them). This page documents what
> the stage does and how it is set, so that you can prepare a project. The settings in `naves.toml` are read and
> checked when the project is loaded; `vegetation-tags.toml` is read only when the stage runs, so for now nothing
> reads it.

Náves plants forests, scrub, orchards, hedges, tree rows and single trees from land cover and OpenStreetMap, on the map
**as built**: after the roads, rails, waterways, buildings, lots and your own objects are placed. Nothing is placed
where one of them stands, and what grows beside a road, rail or river follows it when the build moved it.

Trees are not objects of the build: they are written to the world after every other object, with the height of the
terrain under them, and your edits of trees are kept by place (see below).

## What is placed from which data

| What | From | Placed as |
|---|---|---|
| Forest | WorldCover tree cover, and OpenStreetMap `landuse=forest`, `natural=wood` | about 250 trees per hectare at least 4.5 m apart (temperate climate; 200 for a cold and 120 for a dry one), size classes 3, 2 and 1 in 50:35:15 %; the species of the altitude band, or the leaf type of the OpenStreetMap area (`leaf_type`, `wood`) |
| Forest edge | the outline of a forest | a band 15 m real wide with the smaller trees and bushes |
| Undergrowth | inside a forest | bushes inside a forest, 50 per hectare (one per 200 m²) in a temperate or cold climate, 25 in a dry one |
| Scrub | `natural=scrub`, WorldCover shrubland (`natural=heath` is grass ground and gets none) | about 400 objects per hectare at least 3 m apart, on scrub ground: bushes, and every sixteenth object is a small tree (one tree per 400 m²) |
| Orchards | `landuse=orchard` | trees in rows 8 m apart and 6 m in the row, fruit trees |
| Vineyards | `landuse=vineyard` | low bushes in rows 2 m apart. The game has no vine model, so a vineyard is rows of low bushes |
| Parks | `leisure=park`, `leisure=garden`, `landuse=cemetery` | one tree per 600 m² |
| Tree rows | `natural=tree_row` | a tree every 8 m |
| Hedges | `barrier=hedge` | a shrub every 1.5 m along the line, each up to 0.3 m off it. The game has no hedge model, so a hedge is a line of shrubs |
| Tree groups | small clusters of tree cover (under 0.1 ha real) | a few trees together instead of a forest |
| Single trees | `natural=tree` | the tree itself, of its `species` or `leaf_type` if it has one |
| Riparian strips | beside rivers and streams | a strip 10 m real wide with one plant per 150 m² |
| Corridor scrub | under `power=line` and `power=minor_line` | low scrub (bushes at 200 per hectare, half the density of scrub) on and beside the line, so that the line is kept free of tall trees; also under cable cars and other aerialways |

The spacing, the intervals and the densities are map metres; the width of an edge band, a cluster, a hole, a riparian
strip and the follow distance are real metres times the horizontal scale. Altitudes are real metres (the height of the
map divided by `scale.height`).

**Slope.** There are no trees on ground steeper than 45 degrees, and from 35 degrees the density is halved.

**Altitude bands.** Which species grow depends on the real height: for a temperate climate beech, oak, ash, maple,
birch, spruce and pine below 800 m, spruce and beech to 1400 m, spruce and larch to 1800 m, a sparse tree line of larch
and spruce to 2000 m, and nothing above. `[[vegetation.band]]` replaces the table.

## What changes the forest

- **Clearings** of 0.25 ha real or more inside an OpenStreetMap forest stay open (meadows, lakes, a cleared slope);
  holes smaller than 0.05 ha real close.
- **Forest closes over dropped roads.** Where the build moved or left out a road, rail or waterway, the forest closes
  over the strip it leaves (the line's half width plus 5 m real), but only where forest lies within 15 m real on both
  sides, so that no line of bare ground remains where nothing is.
- **Young growth and rock on earthwork.** Where the build moved the ground by 1 m or more, only small trees (size
  classes 1 and 2) stand, not full-grown ones. *This rule is provisional: it is an open question with the maintainer
  and may change.* From 0.5 m of earthwork the ground itself changes, and on steep earthwork it is rock. See
  [Ground](ground.md#ground-under-the-vegetation-not-yet-switched-on).

## Hedges and roadside trees move with the road

OpenStreetMap draws a hedge or a tree row beside a road. The build often moves that road (a smoother curve, a different
junction, a bridge approach). A hedge, a tree row or a single tree that stands within 15 m real of a road, rail or
waterway moves with it, keeping its side and its distance, as long as the line turns by no more than 30 degrees; the
gap to the road's edge stays 0.5 m or more. Where there is no room (against a building, across another road) the part
is cut and **counted**: the report holds `followers_dropped` and the finding
[`vegetation_followers_dropped`](troubleshooting.md#vegetation) gives the count and where the line with the longest
dropped part begins.

## The settings

All of them are in `naves.toml`; see [Project file](project-file.md#vegetation) for the fields.

- `[vegetation]` has `seed` (every random choice starts from it, so the same inputs and the same seed give the same
  trees) and `density` (a factor on every fill; 0 plants nothing).
- `[[vegetation.band]]` sets which species grow at which height.
- `[[fill]]` replaces one of the thirteen presets (spacing, density, slope limits, scale, models).
- `vegetation-tags.toml` beside `naves.toml` says what each plant model of the game is (only the game's own plant archives are used, not the models of a mod).

## Your edits

A tree you moved, replaced or removed in the GUI is an edit with the id of the tree. A rebuild finds the tree again by
its id (and by place, within 3 m, if the id changed) and applies the edit. An edit that finds no tree is reported like
an edit of any object (`orphaned_edit`) and kept as an object of its own.

## The report

`report.json` has a `vegetation` section:

| Field | Meaning |
|---|---|
| `trees` | plants placed (trees, bushes and hedge plants) |
| `per_km2` | plants per square kilometre of the map |
| `by_fill` | how many came from each preset |
| `by_band` | how many stand in each altitude band (`below_800m`, ..., `above`) |
| `forest_share` | the share of the ground that is forest |
| `typed_by_osm`, `typed_by_band` | the share of all plants that belong to the forest (forest, edge, undergrowth, tree groups) and stand where OpenStreetMap gave the forest a leaf type, and the rest (one minus it): hedges, parks, rows and single trees count with the altitude band |
| `followers_moved`, `followers_dropped` | hedges, rows and single trees that moved with a line, and that lost a part for want of room |
| `followers_dropped_site` | where the line with the longest dropped part begins |
| `line_gap_cells` | forest cells that closed over a line the build moved or left out |
| `earthwork_cells` | ground cells that earthwork turned to rock or grass |

## Findings

The build checks the result and reports (see [Troubleshooting](troubleshooting.md#vegetation)): a plant inside a
road, path, water bank, rail bed, building, lot, bridge deck, placed model, ski piste or aeroway (`tree_on_road`, `tree_in_water`,
`tree_on_rail`, `tree_in_building`), a tree above the tree line (`tree_above_tree_line`; bushes are not checked, they are not placed by band), hedges and rows that lost
room (`vegetation_followers_dropped`), and the two findings about the tag file (`vegetation_model_missing`,
`vegetation_model_untagged`).
