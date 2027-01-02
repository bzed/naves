<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Vegetation

> Every build plants the vegetation, the [forest objects](#forest-objects) and the [rocks](#rocks). They need the
> plant archives of the DayZ Server install (`addons/plants.pbo`, and `plants_bliss.pbo` and the DLC archives where
> installed; the *Pinus mugo* that come with Náves do not replace them). Without `plants.pbo`, or when a listed
> [tree cover file](#measured-tree-cover) cannot be read, a build stops and names the file; the editor and the MCP
> server still make the map, without all three, and say so in a warning. With the densities at 0 the files are not
> needed, see [Turning them off](#turning-them-off). They make the map slower to build: on the Berchtesgaden example they
> take about 40 seconds, also each time the editor builds the roads again.

Náves plants forests, scrub, orchards, hedges, tree rows and single trees from land cover and OpenStreetMap, on the map
**as built**: after the roads, rails, waterways, buildings, lots and your own objects are placed. Nothing is placed
where one of them stands, and what grows beside a road, rail or river follows it when the build moved it.

No plant, forest object or rock stands in the water as it is laid, in the bed of a river or stream (also a dry one) or on
a culvert pipe. Banks and shores are planted down to the water.

Trees are not objects of the build: they are written to the world after every other object, with the height of the
terrain under them, and your edits of trees are kept by place (see below).

## What is placed from which data

| What | From | Placed as |
|---|---|---|
| Forest | WorldCover tree cover, and OpenStreetMap `landuse=forest`, `natural=wood` | trees in stands, each tree spaced by its crown and at least 3 m from the next, 2 m where only small trees stand (see *Stands and crowns* below); the species of the stand, which come from the altitude band or from the `species`, `genus` and `leaf_type` of the OpenStreetMap area |
| Forest edge | the outline of a forest | a soft edge that wanders with the outline: hedge bushes in clumps outside it, bushes, small trees and a few wild fruit trees inside it (see *The forest edge* below) |
| Undergrowth | inside a forest | bushes inside a forest, 50 per hectare (one per 200 m²) in a temperate or cold climate, 25 in a dry one |
| Scrub | `natural=scrub`, WorldCover shrubland (`natural=heath` is grass ground and gets none) | about 400 objects per hectare at least 3 m apart, on scrub ground: bushes, and every sixteenth object is a small tree (one tree per 400 m²) |
| Orchards | `landuse=orchard` | trees in rows 8 m apart and 6 m in the row, fruit trees |
| Vineyards | `landuse=vineyard` | low bushes in rows 2 m apart. The game has no vine model, so a vineyard is rows of low bushes |
| Parks | `leisure=park`, `leisure=garden`, `landuse=cemetery` | one tree per 600 m² |
| Tree rows | `natural=tree_row` | a tree every 8 m |
| Hedges | `barrier=hedge` | a shrub every 1.5 m along the line, each up to 0.3 m off it. The game has no hedge model, so a hedge is a line of shrubs |
| Tree groups | small clusters of tree cover (under 0.1 ha real) | a few trees together instead of a forest, spaced by their crowns like the forest |
| Single trees | `natural=tree` | the tree itself, of its `species` or `leaf_type` if it has one |
| Riparian strips | beside rivers and streams | a strip 10 m real wide with one plant per 150 m² |
| Corridor scrub | under `power=line` and `power=minor_line` | low scrub (bushes at 200 per hectare, half the density of scrub) on and beside the line, so that the line is kept free of tall trees; also under cable cars and other aerialways |

The spacing, the intervals and the densities are map metres; the width of an edge band, a cluster, a hole, a riparian
strip and the follow distance are real metres times the horizontal scale. Altitudes are real metres (the height of the
map divided by `scale.height`).

**Slope.** The forest, its edge and its undergrowth grow on slopes of up to 60 degrees: at full density up to 40 degrees,
falling evenly to a quarter at 60. Where the cover of the forest is [measured](#measured-tree-cover), the data decides how
many trees stand there. Above 45 degrees there are no big trees (size 3). Everything else that is planted ends at
45 degrees, with half the density from 35 degrees on (the thickets of mountain pine on drawn scrub are not thinned). A
`[[fill]]` of your own has the limits that it sets, by default 45 and 35 degrees, also for the forest.

**Cliffs.** Soil does not stay on a cliff: ground with forest floor, grass, meadow or scrub turns to rock where the slope,
taken over about 12 m of the map, is above a limit that wanders between 40 and 50 degrees with a noise of 30 m. So the
border is irregular and flatter ledges keep their floor. The trees of a steep forest stand on that rock. Ground that you
painted, roads, beds, lots and settlement ground stay as they are; the report counts the cells (`cliff_cells`).

**Altitude bands.** Which species grow depends on the real height: for a temperate climate beech, oak, ash, maple,
birch, spruce and pine below 800 m, spruce and beech to 1400 m, spruce and larch to 1800 m, a tree line of larch
and spruce to 2000 m, a belt of dwarf pines to 2300 m, and nothing above. A cold climate has birch and spruce to
1200 m and a belt to 1350 m, a dry one pine and olive to 1500 m and a belt to 1700 m. `[[vegetation.band]]` replaces
the table. These default bands are Europe's: a map whose centre lies outside a rough outline of Europe (with the British
Isles, Iceland, the north side of the Caucasus and up to the Urals; without Madeira, the Azores, the Canaries, Svalbard
and Cyprus) gets a warning when it uses them, and so does a map
that lies wholly above the tree line without tree cover data (see [Troubleshooting](troubleshooting.md#vegetation)).

**Where the tree line lies.** The first of these that gives a line counts, and the last band with trees then ends there:

1. your own `[[vegetation.band]]`, used as they are;
2. the highest measured trees of the [tree cover files](#measured-tree-cover);
3. the highest drawn wood: the forest outline of OpenStreetMap and the land cover. Of the steps of 50 m real height
   with at least 5 ha real, it is the top of the highest with wood on a tenth of its ground. Ground that OpenStreetMap
   draws as scrub, rock or other open land is no wood, also where the land cover sees trees on it. At least two such
   steps without wood must lie above the line, and it may be no more than 400 m below that of the profile;
4. the height of the profile (2000 m for a temperate map).

With a line from 2 or 3 the belt of bushes above it is 150 m deep. The report names the line and where it comes from
(`tree_line_m`, `tree_line_from`). A map of the alpine profile that rises above its tree line and lists no tree cover
file gets a warning: `naves treecover fetch` gets the measured line and density.

**The tree line of a place.** A plant does not use the real height of its place but an *effective height*: the real height, plus
a smooth noise (two octaves of about 400 m and 120 m real, at most 60 m in all) that makes a boundary wander up and
down the slope instead of following one contour, plus an aspect term: on a temperate map up to 80 m on a south-facing
slope and minus up to 80 m on a north-facing one, in proportion to the slope (nothing on flat ground; on a map of the
southern hemisphere, a negative `area.center_lat`, the signs swap). The noise depends only on the project seed
(`[vegetation] seed`) and the place, so a rebuild gives the same tree line and an edit elsewhere changes nothing here.
Within 50 m of the boundary between two bands a plant picks the band above with a probability that runs linearly from
0 to 1 over 100 m, so the bands mix instead of ending in a line. Over the last 250 m below the tree line (the top of
the last band with trees) the forest density falls smoothly to 0.3 of the band's, in clumps (the gaps open where the
noise is low), no tree of size 3 grows in the last 250 m below the line and only size 1 in the last 200 m and above it
(a model of size 1 is the only one asked for), and the scale of a tree falls to 0.8 of its normal at the line. From 250
to 800 m below the line the chance that a tree of size 3 may stand rises evenly from 0 to 1; a tree that may not is one
of size 2, so that the other sizes keep their shares, except a species that has no smaller model (black poplar), which
keeps its size 3 until 250 m below the line. The spacing follows the crowns, so that smaller trees stand closer and the
cover stays. Small crowns cannot cover the ground 3 m apart, so where only trees of size 1 may stand (alpine profile)
the least distance between two trees is 2 m; with measured tree cover the cover then stays close to that of the data
there too. The boreal and dry profiles have their own limits:
no size 3 in the last 150 m, size 1 in the
last 50 m and no chance in between.

**The size line** (alpine profile only). The sizes and the scale of the trees follow the *size line*: the highest
measured trees (see *Measured tree cover*, also where the Copernicus data covers the map; dwarf pine is no tall tree,
so at a place where a file without `low_growth` has a measurement that one counts) where they lie below the tree line
of the bands, else that tree line. The bands, the thinning and the belt stay where they are; a project with its own
`[[vegetation.band]]` uses their tree line. The distances in the last paragraph that concern sizes and scale are
measured from the size line.

**Pines high, spruce low** (temperate climate, alpine profile, default bands). In the last 500 m below the size line a
needleleaved tree becomes a Scots pine (`pinussylvestris`) of the same size and stand, with a chance that rises evenly
from 0 to 0.8 at the line and stays there above it. This holds with and without tree cover data, for the trees of the
Kampfzone too (which are then pines of the belt). A `species` or `genus` that OpenStreetMap gives the forest or the
tree wins where the game has a model of it (a name without one, `Abies alba` for one, counts as untagged), and so do a
project's own `[[vegetation.band]]` or `[[fill]]` models.

**A tree line for each climate.** The numbers above are the *alpine* profile, which a temperate climate uses. A cold
climate uses the *boreal* profile and a dry one the *dry* profile; `tree_line_profile` in the `[vegetation]` section
of `naves.toml` (`"alpine"`, `"boreal"` or `"dry"`) takes another one for the map. The three are starting values to be
judged in the game.

| Profile | Climate | Tree line | Towards the line | Above the line | Stands | Aspect |
|---|---|---|---|---|---|---|
| `alpine` | temperate | 2000 m, belt to 2300 m | thinning over 250 m to 0.3 | dwarf-pine belt with closed thickets, planted with Náves' own *Pinus mugo* on a temperate map | 25 % of the area, all conifers | south side higher, 80 m |
| `boreal` | cold | top of the last band (1200 m), belt 150 m deep | thinning over 150 m to 0.3, no size 3 | sparse patches of dwarf birch and low spruce bushes | 10 %, spruce only | south side higher, 40 m |
| `dry` | dry | top of the last band (1500 m), belt 200 m deep | open pine woodland, thinning over 300 m to 0.2 | scrub in loose patches (the small models of the band's trees: with the default bands only the low Aleppo pine `b_pinusbrutia_1s`, the game has no small olive), no thicket | 15 %, pines only, on the north-facing (shady) slopes only | north side higher, 80 m (moisture) |

The profile also sets how far the belt reaches in the default bands and what its bushes are. With your own
`[[vegetation.band]]` the bands are yours and the profile only sets the noise, the aspect, the thinning and the stands.
A dry map's lower tree line (the forest ending downwards into steppe) is not modelled.

**Dense stands.** A second seeded noise (wavelengths of about 150 m and 50 m real) marks *stands*, of roughly 30 to
150 m across, which cover the share of the table. In the last stretch below the tree line, where the forest thins out
(250 m on the alpine profile), a stand keeps the band's full density and holds conifers only (the band's needleleaved
trees on the alpine profile, spruce on the boreal one and pines on the dry one; no broadleaved tree), and the size
limits above still apply, so a stand near the line is a thicket of small conifers. Outside the stands the thinning
stays, so dense stands lie next to open ground and single trees. A place is a stand only where its band has a tree
that the rule accepts (a needleleaved tree on the alpine profile, a tree of the profile's species, `picea` or `pinus`,
on the other two). Your own bands are never replaced by the profile's species: a band of birch only on a cold map, or
of beech only on an alpine one, has no stands and thins like the rest of the forest. The bushes of a stand (the
undergrowth and the bushes of the forest edge) are needleleaved too, from the band's own bushes; where the band has
none, a stand has no undergrowth.

**The forest edge.** The outline of a forest is not a line: the distance to it is shifted by noise of up to 6 m real
either way (wavelengths of 45 m and 17 m real), so that the edge wanders. Measured from that shifted outline, in real
metres, so that a map at half scale has an edge half as wide:

| Distance | What grows |
|---|---|
| 10 to 0 m outside | hedge bushes in clumps, from none at 10 m to as many as at the outline (about 40 % of the ground has none) |
| 0 to 10 m inside | the edge in full: bushes, 90 % of its plants at the outline, falling to 30 % at 15 m, and small trees (size 1 and 2, crown radius up to 5 m, of the species of the stand) |
| 10 to 18 m inside | the edge fades out and the forest's own trees fade in; undergrowth grows from the outline inward |

The edge has 800 plants per hectare of the map at 2.5 m spacing. Inside the forest the shifted distance is never below
the smaller of the plain distance and 4 m (times the factor below), so that a narrow wood keeps its trees. The zones shrink with a narrow wood:
where the widest distance to the outline inside, found at the place and around it within 18 m real, is `w` and below
16.6 m real, the distance inside is multiplied by 18 / max(`w`, 4) before the noise is added, so that the middle of a
wood narrower than 33 m real lies at 18 m (at least 12 m with the noise) and is forest and not only edge. A wood 12 m real wide has at least 3 forest trees per 100 m of map along it (and
11 trees with those of the edge), and no stretch of more than 40 m of map without a tree.

Outside the forest nothing of the forest, its edge or its undergrowth grows except on grass and meadow:
not on scrub (it has its own fill), fields, orchards, settlement ground, roads or water. A wood of 0.12 ha real still
has bushes and at least one tree. In the
lowest altitude band of a temperate map (below 800 m with the default bands, where the band has broadleaved trees),
6 % of the edge's trees are wild apple, pear or plum trees (`malus`, `pyrus`, `prunus` models of the tag file marked
`fruit`, crown radius up to 5 m), 20 % where settlement ground lies within 300 m real (looked for on rings at 100, 200 and 300 m real, so a small settlement between them can be missed); a cold or dry map has none. If a
band's trees all have a crown larger than 5 m, the edge takes the smallest crown there is. A `[[fill]]` of
`forest_edge`, `undergrowth` or `forest` keeps its models, spacing and density, and the zones above apply to it too.
In a dense stand the edge keeps the needleleaved rule.

**Scrub follows the altitude.** Scrub takes its plants from the altitude band at the place, like the undergrowth: in a
band with broadleaved trees the scrub bushes (rose, elder, blackthorn, hawthorn, hazel) in the share of the band's
`broadleaved` and otherwise the band's own bushes; in a conifer band the band's bushes (or the small models of its
trees); in the dwarf-pine belt the plants of the belt (without the trees of the Kampfzone); above the last band no
scrub bush. On an alpine map scrub near and above the tree line is mountain pine (see below). Towards the tree line scrub thins out like the forest (to 0.3, in clumps), but not as a stand: scrub is
no part of a stand. The small trees of scrub (every sixteenth object) are the band's own trees of size 1 and 2, weighted
by the band's species shares, so a conifer band has conifers only; above the last band with trees there are none, except
the small Scots pines of a belt planted with the game's plants (see below), which scrub has too and which are the `1f` model at the belt's scale (`belt_pine_scale`, 1.0 by default). If a band of your
own has no bush model for its species, its scrub falls back to any bush of the climate (as the undergrowth does); the
default bands have bush models.

**The dwarf-pine belt.** A band with bushes and no trees (`bushes = { ... }` without `trees`) is a belt of bushes: the
default temperate set has one from 2000 to 2300 m, which Náves plants with its own *Pinus mugo* (see *Pinus mugo*
below; the numbers of plants, spacings and scales in this paragraph are those of a belt with the game's plants). Its bushes (the `dwarf_pine` preset: the spacing of the forest
edge, 2.5 m) stand in patches of about 20 to 80 m with open ground between them (on the alpine profile the patches
cover about 70 % of the ground, on the boreal one 35 % and on the dry one 40 %). A patch has 2.4 to 4.8 times those
plants (960 to 1920 per hectare of the map, at a spacing of 1.14 m): the factor comes from the seed and the place (a
cell of an irregular grid of about 80 m real), so that neighbouring patches differ, and a large patch can have more
than one. The crowns may stand in one another, so that such a patch cannot be walked through everywhere. Over the outer 15 m real or so of
a patch the plants get sparser, down to about one in five at its edge, so that a patch does not end in a hard line at
bare ground. Neither the thickets nor the single trees of the Kampfzone have this factor or the thinning. They grow on grass, meadow, scrub
and forest ground, and (except on an alpine map, see the next paragraph) on rock up to a slope of 35 degrees (real mountain pine grows on limestone and scree; steeper
rock stays bare). They never grow on tarmac, settlement ground, water beds, farmland, orchard ground, sand or bare
soil, not on snow except on a cold map or with the boreal profile, and not on slopes above 45 degrees. Painting one of
those grounds keeps the belt off a place; painting rock does so only where the slope is above 35 degrees (on an alpine
map at any slope, unless scrub is drawn there). On the alpine profile the stands of the belt are *closed thickets*: the same noise as the
forest's stands, with larger plants (a scale of 1.4 to 1.8 instead of 0.9 to 1.1, because the bush models are small; a
`[[fill]]` with the id `dwarf_pine` and a `scale` of its own raises that scale in the same proportion) at 0.8 of the
spacing of a hedge (1.2 m, so that the crowns touch; the tags hold no crown size, so this is a factor on the hedge
spacing, to be judged in the game) and at the density that goes with it. In its lowest 100 m a few single small trees
of the last band with trees stand between the patches (the *Kampfzone*) at 0.6 of their scale (a small Scots pine there is a pine of the belt, see below); only the alpine profile
has them. There is no forest in a belt of bushes, and no tree of a mapped `natural=tree` either: it is not planted
where the bands let none grow (the Kampfzone excepted).

**Where mountain pine grows on an alpine map.** On the alpine profile with the default bands, the dwarf pine follows
what the map draws. This holds on a map with a tree line from a tree cover file or from the drawn wood, and on one
with ground above the line of the profile:

- *Drawn scrub is mountain pine*: scrub (`natural=scrub`, the land cover's shrubs and the scrub that you paint) from
  500 m real below the tree line up is planted with the plants of the belt as closed thickets with clear edges and
  narrow gaps, instead of ordinary scrub. In the lowest 100 m both stand side by side; further down it is ordinary scrub.
- *Between the last trees*: in the upper 300 m of the forest, thickets fill the gaps that open there. They take a share
  of its ground that rises from nothing to 30 % at the tree line. Dense stands have no gaps, and where the tree cover is
  measured the thickets take no more than it leaves open.
- *Above the tree line*: where the map draws scrub within 300 m real of the height of the line (at least 5 ha real),
  only that scrub is mountain pine, besides the single small trees of the lowest 100 m. Without it the belt above is
  assumed as described before, but on grass and meadow only, not on rock, scree or moss.
- *Not on a crest*: a place more than 10 m real above the mean height of its surroundings (120 m real to every side) has
  no mountain pine, unless scrub is drawn there.
- *Above the belt*: single low pines stand in hollows with grass (at most two per hectare; the fill `dwarf_pine/low`).
- *Measured low growth*: where a tree cover file with `low_growth = true` measures the belt, its cover decides how much
  stands there, also on drawn scrub, which has no other bushes there. The rules for crests and rock hold as well.

No tree stands on ground that OpenStreetMap draws as `natural=bare_rock` or `natural=scree` from 300 m real below the
tree line up, whatever the land cover says, and no mapped single tree or tree row either.

***Pinus mugo*.** The game has no dwarf mountain pine, so Náves brings two models of its own: one that lies flat on the
ground and a taller, full-grown one. The belt of the alpine profile on a temperate map with the default bands is planted
with them, in its patches and thickets and in the scrub that lies in it; the single small trees of the Kampfzone stay
the game's trees.

- *Which of the two* depends on the height within the belt, which wanders with the tree line: only full-grown plants
  in the lowest quarter, only flat ones in the top 30 %, and between them a share of flat ones that rises evenly.
- *How many*: in a thicket the crowns have together 1.1 times the area of the ground, in a patch 0.5 to 1.0 times (by
  the factor of the patch, less towards its edge). With crowns of 1.5 m radius that is about 1540 flat plants per
  hectare of the map in a thicket and 700 to 1400 in a patch; full-grown plants are larger, so there are fewer of them.
- *Scale*: 0.85 to 1.15, in patches and thickets alike (scrub keeps its own scale).
- *Slope*: the flat plant follows the ground under it up to 35 degrees, the full-grown one half of the slope up to
  15 degrees, both with the small random lean of a bush on top. They are sunk only for the part of the slope that they
  do not follow. A plant that you move or replace takes the slope of the place where it stands afterwards. The game's
  plants do not follow the slope. A plant that you [place by hand](gui.md#placing-models) is not leaned with the slope
  either: it stands upright until you give it a pitch and a roll (**Shift+G** lays it along the ground).

A `[[fill]]` with the id `dwarf_pine` and without `models` changes them in proportion: its `density_per_ha` against
400, its `scale` against `[0.9, 1.1]`. Its `spacing_m` is not used in patches and thickets, the spacing follows from
the number of plants (it is at least 0.5 m, which is less than any `[vegetation] density` from 0 to 4 needs with the
default fill). Larger plants are fewer, so that the crowns cover the same ground.

The belt has the game's plants, as described in the next paragraph, on a cold or dry map, with another profile, with
`[[vegetation.band]]` entries of your own, with a `dwarf_pine` fill that names `models` (that belt has those models),
and when your `vegetation-tags.toml` [takes one of the two models away](#taking-the-two-models-out-of-the-belt). A
`dwarf_pine` fill none of whose models is in the game counts as one without `models`.

*The models* are part of Náves: `naves\plants\pinus_mugo\b_pinusmugo_flat.p3d` and
`naves\plants\pinus_mugo\b_pinusmugo_full.p3d`, the same paths in every world. The tag file marks both with `belt`, so
nothing but the belt chooses them automatically; a `[[fill]]` that names one plants it anywhere, and a tree edit may put
one in the place of any plant. When a world has at least one of them, the build puts a second archive beside that of the
world, `addons/naves_plants.pbo`, signed with the same key, and the world requires its addon `Naves_Plants`. The archive
is part of the mod of the world: players and servers need nothing more than that mod and its key. A world
without them has no second archive. A world with the name `plants` cannot use them, because its own archive has that
file name. The models, their textures and the scripts that make them are in the folder `models/` of the source code
under CC0: you may take, change and use them elsewhere, without naming anyone.

**A belt with the game's plants.** On the alpine profile they are chosen by code from the tag file: about 35 % are small Scots pines
(`t_pinussylvestris_1f`, size 1, at `belt_pine_scale`, 1.0 by default, and sunk 2.5 to 2.9 m; any small Scots pine
where that model is missing) as stand-ins for the dwarf pine, the rest are the bushes of the belt's band
(`b_piceaabies_1f` and `b_piceaabies_1fb` by default, a bush at 0.9 to 1.1 of its scale, 1.4 to 1.8 in a thicket). The
pines need a tagged `pinussylvestris` of the climate; where a model is missing its share becomes bushes of the band,
without a finding. No archive beyond the base game is needed, and a project can still name any model it likes in a
`[[fill]]` of its own. A belt of your own (a `[[vegetation.band]]` with `bushes` only) gets the same mix when the
profile is the alpine one, and only its bushes on the other two. A tree of the belt keeps the distances of a tree from
roads, buildings and the like, not those of a bush. The other candidates to judge in the game, the dwarf birches
`betulanana` and `betulahumilis` (Sakhal), are not part of the default: a boreal belt takes the cold climate's bushes
of the tag file, and Sakhal's dwarf birch only once the tag file says every install has it.

### Taking the two models out of the belt

Your [`vegetation-tags.toml`](project-file.md#vegetation-tagstoml) only replaces or adds lines, so leaving a model out
of it changes nothing. To get the game's plants back in the belt, replace both lines with an empty `climate` and keep
`belt = true`, so that nothing chooses the models automatically:

```toml
'naves\plants\pinus_mugo\b_pinusmugo_flat.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 1, stand = 'solitary', climate = [], belt = true }
'naves\plants\pinus_mugo\b_pinusmugo_full.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 2, stand = 'solitary', climate = [], belt = true }
```

One of the two lines is enough to end their use in the belt, as the belt takes both models or neither. A `[[fill]]` or a
tree edit that names a model still plants it.

### A fill with these models

A `dwarf_pine` fill that names `models` gets the figures of the game's plants, not the ones above: it keeps its own
`spacing_m`, `density_per_ha` and `scale` (thickets use 1.4 to 1.8 for the default `scale`). To cover the ground about
as the default belt does (a thicket 1.1 times, a patch 0.5 to 1.0 times) with the flat plant alone:

```toml
[[fill]]
id = "dwarf_pine"
form = "bush"
spacing_m = 1.73
density_per_ha = 294.0
tilt_deg = 8.0
models = { 'naves\plants\pinus_mugo\b_pinusmugo_flat.p3d' = 1.0 }
```

With the full-grown plant alone (`b_pinusmugo_full.p3d`), whose crown is larger, use `density_per_ha = 216.0`. These
figures hold for the default `scale` and follow from it: the plants of a thicket are then 1.4 to 1.8 times the size of
the model, larger than those of the default belt, and fewer. With another `scale` the ground that they cover changes
with its square, so divide the density by that square: plants of twice the size need a quarter of the density. Keep
`spacing_m`: the thickets' density follows from it.

## Measured tree cover

[`naves treecover fetch`](cli.md#naves-treecover-fetch) gets the share of the ground under crowns that satellites
measured, and lists it in [`sources.tree_cover`](project-file.md#sourcestree_cover). In Europe it gets the
[Copernicus data](credits.md#tree-cover-copernicus-tree-cover-density) of 10 m first and the worldwide Hansen data of
30 m after it. The Copernicus data leaves out some dwarf pine (where its images cannot tell it from trees), so the
dwarf-pine belt can come out barer than it is in reality. With the data the forest is as
closed or open at each place as it is in reality. Without a listed file the density is random, as described in
*Stands and crowns* below; a build with a forest says so once in its progress lines, and one of a mountain map in its
warnings.

**Where it is measured.** At a place, the first listed file with a measurement counts. The value of a forest cell is
the mean of the measurements within a disc 50 m real across, over forest cells only, so that a meadow beside a wood
does not thin its edge. A cell is measured if at least half of the forest cells of its disc are; elsewhere the density
is random. Within 25 m real of the edge of the forest outline the cover is at least 10 % (a 10 m pixel misses narrow
woods and tree rows), except in the last stretch below the tree line and above it; further inside the data counts as
it is, down to no trees.

**From cover to trees** (the default forest only; a `[[fill]]` `forest` of your own keeps its spacing and density).
The closeness `k` of the crowns follows the cover. Below the cover that the loosest stand gives (about 60 %), trees are
left out in clumps of about 30 m real, so that open woods have groups and gaps. At such a place the random closeness,
`density_variation`, the thinning of cold and dry climates, the lower limit of 50 % cover, the thinning towards the
tree line, the thinning on slopes from 40 degrees and the close spacing of the dense stands are not used: the data
already holds what they stand for. `density`, the band's `density`, the species, the age, the size limits, the slope
limit of 60 degrees, the earthwork, the keep-free distances and the soft edge still apply.

**The dwarf-pine belt.** Where a file with `low_growth = true` has measurements (within 5 km real), the belt covers as
much ground as the largest value of all files says, on average over the 50 m disc. Without such data the **tree line**
is taken from the highest measured trees: the top of the highest 50 m step of real height (of at least 5 ha) that has
trees (30 % cover or more) on a tenth of its ground. It is used only if at least two such steps lie above it, it is no
more than 400 m below the line of the profile, the `low_growth` data covers less than half of the map and the project
has no `[[vegetation.band]]` of its own. The bands then end their trees there, and the belt above it is assumed: 30 %
cover at the line, falling to nothing 150 m real higher, patchy by a seeded noise; where the data has more, the data
counts. In a measured or assumed belt, a cover of 60 % or more is a closed thicket (on the profile that has thickets)
and less gives patches that cover that share. Where the tree line cannot be taken this way, it comes from the drawn wood
or the profile (see *Where the tree line lies*), and without `low_growth` data the belt is as described above. On an
alpine map the assumed belt gives way to drawn scrub (see *Where mountain pine grows on an alpine map*).

The build writes the credit of every listed file to `ATTRIBUTION.txt` (see [Credits](credits.md)), and the report says
how much was measured (see *The report*). A listed file that is missing or cannot be read stops the build.

## Stands and crowns

The forest is not one even carpet. It consists of **stands**: a connected wood under 5 ha real is one stand, a larger
forest is split into irregular stands of about 3.6 ha real on average. Every stand draws, from the seed and its own
place, what it is made of:

- **Monoculture or mixed**, half and half. In a monoculture 95 % of the trees are the main species (so that at least
  90 % stand), drawn from the trees of the altitude band in proportion to their shares, with spruce counted three
  times. A mixed stand has the band's trees, each at its share times a factor of 0.3 to 1.7.
- **Age**: young (20 % of the stands; size classes 1 and 2), middle (35 %; mostly size 2) or old (45 %; mostly size 3).
  The size limits of the tree line and of earthwork still apply.
- **Closeness**, see below.

**OpenStreetMap** is honoured: `species` (else `genus`) of a forest area names the main species of all its stands (a
list separated by `;` shares the main part equally), `leaf_type` limits every stand in the area, its main species
included, to that leaf type. A name the game has no model for is skipped, and an area without a usable name counts as
untagged. A `genus` such as `Picea` matches every species of the genus. Altitude decides the rest, but not whether a
named species may grow, except above the tree line.

**The ground under a stand** is the needle or the leaf floor of its trees (see *The forest floor* in the Ground
chapter).

**Crowns.** A tree is drawn first and then a place is looked for: two trees of the forest or of a tree group stand at
least `k` times the sum of their crown radii apart, and never less than 3 m (2 m where only trees of size 1 may stand, alpine profile). The radius of a crown is half the larger
horizontal side of the model's bounding box, read from your install, times the scale of the tree, so a large oak needs
much more room than a spruce. `k` is the closeness of the stand, between 0.65 and 0.65 + 0.4 times `density_variation`
(at most 0.85); 0 gives every stand the closest `k`. Cold and dry forests are thinner: `k` is then divided by the
square root of 0.8 (cold) or 0.48 (dry), which gives about 80 % and 50 % of the temperate number of trees. In a
temperate climate at `density` 1 the crowns of a closed forest cover at least half of the ground, except where the
tree line, a steep slope or a keep-free distance thins it; cold and dry forests have no such limit. `density` divides
`k` by its square root as well (the lower limit then holds from `density` 1 up only); 0 plants nothing. The dense
stands near the tree line keep their conifers and grow at the closest `k`, in every climate. Tree groups use the same
spacing around their centre tree.

A `[[fill]]` with the id `forest` or `tree_group` keeps its own spacing and density (and the density that varies, see
below): it is not spaced by crowns, and the climate does not thin it.

## What changes the forest

- **Clearings** of 0.25 ha real or more inside an OpenStreetMap forest stay open (meadows, lakes, a cleared slope);
  holes smaller than 0.05 ha real close.
- **Forest closes over dropped roads.** Where the build moved or left out a road, rail or waterway, the forest closes
  over the strip it leaves (the line's half width plus 5 m real), but only where forest lies within 15 m real on both
  sides, so that no line of bare ground remains where nothing is. A railway that was left without track (no piece fits
  it) keeps its gravel bed free of plants, as the bed of a laid track is, and the forest does not close over it.
- **Young growth and rock on earthwork.** Where the build moved the ground by 1 m or more, only small trees (size
  classes 1 and 2) stand, not full-grown ones. *This rule is provisional: it is an open question with the maintainer
  and may change.* From 0.5 m of earthwork the ground itself changes, and on steep earthwork it is rock. See
  [Ground](ground.md#ground-under-the-vegetation).

## Power lines and the crown rule

Without the [power line stage](power-lines.md) (not switched on yet) trees keep 4 m from a `power=minor_line` and
15 m from a `power=line`, counted to the trunk. With it, the strip follows the lines as they are built. For small
lines:

- **No crown over the line.** A tree stands at least its own crown radius plus 2.5 m from the centre line, and at
  least 4 m. A small tree may stand at 4 m, a wide beech at 9 m.
- **Bushes stay** in the strip, but none within 1 m of a pole (of the base of a tower).
- A `power=line` keeps its 15 m to each side along its towers as they are built, with no crown rule.
- Where a line is not built through (an interruption, a span without wires), the strip of the OpenStreetMap line
  stays as above.

Single trees elsewhere in a stand can change when a line is built or moved. The trees of a stand are drawn one
after the other, so where one place is kept free, the trees drawn after it can be others and stand elsewhere. The
density and the spacing of the forest do not change.

## Forest objects

Hunting stands, feeding shacks and racks, beetle traps, anthills and rows of wood piles are placed in the forest, the
mapped ones (`amenity=hunting_stand`, `amenity=game_feeding`) and random ones by the densities of
[`[forest_objects]`](project-file.md#forest_objects). They are placed on the finished terrain before the trees, which
keep off each of them; a hunting stand also has an open view in front and a feeding shack a free strip before its
ladder. Plants in these places are only taken away: every other plant is the same as without the objects, and nothing
fills in. The objects change no terrain, ground class or forest outline. The build adds the addons of their models to the world
and checks the installed models against the boxes it was made for; another size stops the build. Stands and shacks
get a loot entry, as every building of the map does.

In the GUI they are [edited like the poles](gui.md#changing-what-the-build-made), and each is a box in the 3D view. `report.json` has a
`forest_objects` section with `mapped`, `random`, `wanted`, `moved` and `left_out` per kind. A mapped object without
a free place is the finding [`forest_object_left_out`](troubleshooting.md#forest-objects-and-rocks).

## Rocks

Big rocks (about 6 to 18 m) and stones (1 to 4 m) are placed in the forest, in the dwarf-pine belt, above it, on rock and
scree and on steep open grass. There are more of them higher up and below rock faces. Above the tree line, grass
goes by height, also where OpenStreetMap maps it as `natural=grassland`. Fields, farmed meadows (`landuse=meadow`),
pastures, orchards, lots, settlements and water get none, also where the same area has `natural=grassland`, and a grassland below the tree line gets none either. Ground that is too steep
for a rock gets none and adds none to the flatter ground beside it. The amount and the colour (grey, or bright for limestone) are in
[`[rocks]`](project-file.md#rocks); the seed is `[vegetation] seed`.

The big rocks are placed after the forest objects and before the trees. Trees keep 1 m from their outline and bushes
0.5 m; plants there are only taken away, and every other plant is the same as without the rocks. The stones come after
the trees and lie between the trunks and bushes, so they change no plant. No rock lies on a road, path, rail bed, water, lot,
building, runway, piste or forest object; stones keep 1 m from a road and big rocks 4 m. Each rock lies on the finished
terrain, leaned with the slope by at most 25 degrees. No rock lies across a step such as a road bank or with its underside over a ledge, and one stone
model (`stone8`) is not used on ground steeper than 22 degrees, where it would stand on one end. The build adds the addons of their models to the world and checks
the installed models against the boxes it was made for; another size stops the build.

In the GUI a rock has a mark like a tree, in a close view of the map only, and a box in the 3D view. It is picked, moved,
replaced and removed like a tree. An
edit is followed by place, within 3 m. A moved or replaced rock is laid on the ground where it now is; a model that is
not a rock stands upright with its zero on the ground. A big rock put in the place of a stone takes the plants under
it away as a big rock does; no stone moves for it, and other stones may lie in it. `report.json` has a `rocks` section: for `stones` and
`big_rocks` the `total` and the number on each ground (`forest_low`, `forest_high`, `belt`, `high_grass`, `high_rock`,
`low_rock`, `high_snow`, `steep_grass`, and `other` for rocks you put elsewhere).

## Turning them off

There is no switch in `naves.toml` for a whole stage, but the densities can be set to 0:

```toml
[vegetation]
density = 0.0

[forest_objects]
hunting_stand = 0.0
feed_shack = 0.0
feed_rack = 0.0
beetle_trap = 0.0
anthill = 0.0
wood_piles = 0.0

[rocks]
density = 0.0
```

`[vegetation] density = 0` plants no trees or bushes, also none of mapped hedges, rows and single trees. The mapped
hunting stands and feeding places of OpenStreetMap are still built. The ground stays as with plants: the forest floor is
painted, and [steep earthwork is rock](ground.md#ground-under-the-vegetation).

A tree that you moved or replaced yourself stays at density 0. `plants.pbo` is needed then only for such a tree, if its
model is in that archive; Náves' own plants need none of the game's. With all the densities above at 0, a listed tree
cover file that cannot be read is no error either, only a warning. The files are still credited.

## Hedges and roadside trees move with the road

OpenStreetMap draws a hedge or a tree row beside a road. The build often moves that road (a smoother curve, a different
junction, a bridge approach). A hedge, a tree row or a single tree that stands within 15 m real of a road, rail or
waterway moves with it, keeping its side and its distance, as long as the line turns by no more than 30 degrees; the
gap to the road's edge stays 0.5 m or more. Where there is no room (against a building, across another road) the part
is cut and **counted**: the report holds `followers_dropped` and the finding
[`vegetation_followers_dropped`](troubleshooting.md#vegetation) gives the count and where the line with the longest
dropped part begins.

## The settings

**Density that varies.** Real woods are loose in one place and closed in the next. A third seeded noise (wavelengths of
about 600 m and 200 m real) gives every place a factor between `1 - density_variation` and 1, and the forest edge,
the undergrowth, the scrub and the `[[fill]]` presets of the forest and the tree groups multiply their density by it
(the default forest and tree groups have their closeness from the stand instead, see *Stands and crowns*). `density` is the upper end: the
densest woods get it, the loosest get `density` times `1 - density_variation`. `density_variation` is 0 to 1 and
0.5 by default; 0 gives the same density everywhere. Rows, lines, single trees, parks, orchards and vineyards keep
their density, and so do the dense stands and the thickets of the belt. The thinning of the tree line and the halving
on slopes multiply with it. The noise depends on the place and the seed only, so the same project gives the same
plants.

**On the ground.** Every plant stands with its foot on the finished terrain. On a slope it is sunk a little, by
0.3 m times the slope: 0.15 m where the ground rises 1 m over 2 m. Náves' own *Pinus mugo* lean with the slope and are
sunk only for the part of it that they do not follow.

**Sunk dwarf pines.** Where the dwarf-pine belt has the game's plants, small Scots pines (`pinussylvestris`, size 1)
stand in for the dwarf pine, and they read as thin upright trees. (A belt planted with Náves' own *Pinus mugo* has such
pines only among the small trees of its Kampfzone.) The belt therefore uses the forest model `t_pinussylvestris_1f` at full size
(`belt_pine_scale`, default `[1.0, 1.0]`) and sinks each pine into the ground by a random depth between 2.5 and 2.9 m
(`belt_pine_sink_m`, a smallest and largest depth, default `[2.5, 2.9]`, `[0, 0]` for none). The depth follows from the
seed and the place of the pine, so a build repeats. The box of the `1f` model is 4.85 m high and about 2 m of crown
shows at the default depth. Both are for the belt's small pines only; bushes and other trees are not
touched. The scale applies to generated pines only, not to plants you place or replace in the editor. A plant you move or
replace in the editor is sunk by what it is and where it stands now: a small Scots pine (size 1) standing in the belt
gets the depth of that place, one anywhere else is not sunk, whichever fill it came from.

All of them are in `naves.toml`; see [Project file](project-file.md#vegetation) for the fields.

- `[vegetation]` has `seed` (every random choice starts from it, so the same inputs and the same seed give the same
  trees), `density` (a factor on every fill; 0 plants nothing), `density_variation` (0 to 1, default 0.5: how loose the stands of
  the forest and the tree groups may be, and how much the density of the edge, undergrowth and scrub varies) and `tree_line_profile` (`"alpine"`, `"boreal"` or
  `"dry"`; without it the climate decides).
- `[[vegetation.band]]` sets which species grow at which height.
- `[[fill]]` replaces one of the fourteen presets (spacing, density, slope limits, scale, models).
- `vegetation-tags.toml` beside `naves.toml` says what each plant model of the game is (the game's own plant archives and the models of Náves are used, not the models of a mod).

## Your edits

A tree you moved, replaced or removed in the GUI is an edit with the id of the tree. A rebuild finds the tree again by
its id (and by place, within 3 m, if the id changed) and applies the edit. This holds too for a tree in a place that
a forest object, the view of a hunting stand or a big rock keeps free: a tree you moved or replaced stays, also there,
and only trees you did not touch are taken away. An edit that finds no tree is reported like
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
| `cliff_cells` | ground cells of a cliff that turned to rock |
| `density_measured_share` | the share of the forest cells whose tree cover is measured, 0 to 1; 0 without a tree cover file |
| `density_by_source` | per listed tree cover file (by its path), the share of the forest cells where it is the first file with a measurement; counted before smoothing, so the shares need not add up to `density_measured_share` |
| `tree_line_m` | the real height of the tree line of the bands, `null` for bands without trees |
| `tree_line_from` | where that line comes from: `bands` (your own), `tree_cover`, `drawn_wood` or `profile` |
| `tree_limit_m` | the real height of the highest measured trees where the tree line was moved to it, else `null` |
| `size_line_m` | the real height that the sizes of the trees follow where it lies below the tree line of the bands: the highest measured trees (alpine profile), else `null` |

## Findings

The build checks the result and reports (see [Troubleshooting](troubleshooting.md#vegetation)): a plant inside a
road, path, water bank, rail bed, building, lot, bridge deck, placed model, ski piste or aeroway (`tree_on_road`, `tree_in_water`,
`tree_on_rail`, `tree_in_building`), a tree above the tree line (`tree_above_tree_line`, measured at the effective height; the belt of bushes holds only the small Scots pines of the belt (of the `dwarf_pine` fill or of scrub) and, in its Kampfzone, the trees of the band below; bushes are not checked, they are not placed by band), hedges and rows that lost
room (`vegetation_followers_dropped`), and the two findings about the tag file (`vegetation_model_missing`,
`vegetation_model_untagged`).
