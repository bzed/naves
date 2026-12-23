<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: forest density from satellite data

Status: design, 2026-12-22, approved by the maintainer. It builds on section 9.9 (stands, spacing by crown,
soft edges) of `2026-11-28-ground-and-vegetation-design.md`. That section and its code are on the branch
`veg-climate-density` and not on `main` yet: **the implementation starts after that branch is merged.** Function names
below are those of that branch at f863034f.

## 1. Intent

A stand of the forest draws its closeness at random (9.9), so a wood is dense or open by chance. Satellite products
say for every place on Earth how much of the ground the crowns cover. With them a forest is dense where the real one
is dense and open where the real one is open: a wood that a player knows looks like itself.

Decided by the maintainer (2026-12-22):

- the best data for the chosen location is used; perfect data does not matter here;
- the measured density works **at every place**, not as one value per stand;
- places without satellite data keep the random density of 9.9;
- dwarf pine that the data shows as dense is right to be dense: real thickets are nearly impossible to cross;
- the low values high up are real, from the maintainer's own experience of the area: above about 1800 m the growth is not
  dense any more and goes down to 0, with more rock and grass;
- where only Hansen has data, a belt of low trees and pines is assumed above the highest trees it registers, with an
  assumed density and randomness.

## 2. Goals, non-goals, anti-goals

- Goal: the crowns of the planted forest cover about the share of the ground that the data gives, place by place.
- Goal: it works anywhere in the world, without an account or a key.
- Goal: a project without the data builds exactly as it does without this feature.
- Non-goal: where forest is. The outline still comes from WorldCover and OpenStreetMap (5.3), the clearings too.
- Non-goal: species, leaf type and age. The stand, the altitude band and OpenStreetMap decide them as before.
- Non-goal: undergrowth, forest edge, scrub, tree groups, parks, rows and single trees. They keep their rules.
- Non-goal: the exact number of trees. The data is a share of ground under crowns, not a count.
- Anti-goal: a build that goes online. Only a fetch does.
- Anti-goal: a forest that is wrong because the data has a hole. "No measurement" must never read as "no trees".

## 3. What the sources gave (measured 2026-12-22)

Checked on 12 × 12 km of the Berchtesgaden example (UTM 33N, 341000 to 353000 E, 5265000 to 5277000 N).

| Source | Area, pixel, year | Access | Verdict |
|---|---|---|---|
| Copernicus HRL Tree Cover Density 2018 ("EU") | EEA countries, 10 m, 2018 | image service of the EEA, no account | **used first** |
| Hansen Global Forest Change v1.13, `treecover2000` and `lossyear` ("Hansen") | world, 30 m, 2000, loss to 2025 | plain files, no account, CC BY 4.0 | **used where EU has nothing** |
| Meta/WRI canopy height v2 | world, about 1 m, mostly 2017 to 2019 | plain files, CC BY 4.0 | rejected: square blocks of 0 m in closed forest. 14.5 % of the WorldCover tree cells with an EU density of 60 % or more have under 5 % cover in it (some of them are dwarf pine, which is lower than the 5 m used) |
| NASA GFCC30TC v003 | world, 30 m, to 2015 | Earthdata account | rejected: account, no better than Hansen |
| Raw Sentinel-2 or Landsat | world | no account | rejected: we would have to build and calibrate our own density model |

Cover in the forest, by real height (EU averaged over about 60 m, over WorldCover tree cells only):

| Height | 5 % / 25 % / median / 75 % / 95 % of the cells |
|---|---|
| 400 to 1000 m | 20 / 60 / 77 / 84 / 91 |
| 1000 to 1400 m | 19 / 65 / 80 / 87 / 94 |
| 1400 to 1800 m | 2 / 40 / 63 / 73 / 86 |
| 1800 to 2000 m | 0 / 0 / 4 / 46 / 75 (9 % of the ground is tree cover) |
| 2000 to 2300 m | no tree cover; EU is under 20 % on all of the ground |

What follows from the measurements:

- **EU counts dwarf pine as trees** where it is dense (seen against the aerial photo between 1400 and 1800 m).
- **EU shows almost nothing in the belt** of the example (2000 to 2300 m), and the maintainer confirms that this is what the
  place looks like. The belt of 9.6, with patches on about 70 % of the ground, is much too green there.
- **EU answers 0 outside its area** (0 around Kyiv and in most of a box in Belarus), and 255 only in part of it. A 0 is therefore
  ambiguous and the fetch has to resolve it (5.2).
- **Hansen is defined as plants over 5 m, but registers some dwarf pine as trees**: in the Tatra it gives tree cover on 69 % of
  the ground 200 to 300 m below its highest trees, where EU averages 6 %. So EU also misses dwarf pine in places.
- **Hansen's files are 400 MB per 10° tile**, but every row is a strip of its own and the strips lie in order. The 530 rows
  of the example are one range of 8 MB.

Hansen and EU around the *tree limit*, the highest 50 m step of real height in which Hansen has trees (cover of 30 % or more,
no loss) on at least 10 % of the ground. Four areas of about 15 × 13 km:

| | Berchtesgaden | Dolomites | Tatra | Pyrenees |
|---|---|---|---|---|
| tree limit | 1900 m | 2150 m | 1900 m | 2250 m |
| ground with Hansen trees, 100 to 0 m below | 16 % | 18 % | 21 % | 17 % |
| the same, 0 to 100 m above | 5 % | 4 % | 8 % | 5 % |
| EU mean cover, 100 to 0 m below | 5 % | 17 % | 0 % | 17 % |
| the same, 0 to 100 m above | 1 % | 3 % | 0 % | 5 % |
| the same, 100 to 200 m above | 0 % | 0 % | 0 % | 1 % |

Above the limit there is a belt, but it is thin: it has faded out 100 to 200 m higher. The fixed tree line of the alpine profile
(2000 m) is 100 m too high for two of the areas and 150 to 250 m too low for the others.

**Licences.** Hansen: CC BY 4.0, commercial use and changes allowed, with credit, licence link and a note of changes.
EU: the user manual of the product (page 55, read on 2026-12-22) says: "The products can be used following the
Copernicus full free and open data policy, which allows the use of the products also for any commercial purpose", and
derived products "are owned by the end users". The data policy (<https://land.copernicus.eu/en/data-policy>) sets three
conditions: name the source, say that the data was changed, do not suggest an endorsement by the EU. **The maintainer
said yes to its use on 2026-12-23.** The quotes, the DOI, the credit and the meaning of the values are in
`docs/research/2026-11-06-imagery-sources.md`, section "Tree cover".

The same manual (page 13) leaves "Dwarf pine / green alder in alpine areas" out of the tree covered area "if no tree cover
can be detected from the 10m imagery". A 0 of EU high up can therefore also be dwarf pine that was not counted. Section 5.5
keeps reading it as no belt, as the maintainer knows the area of the example; to be judged in the game.

## 4. Approaches

1. **One value per stand**: a stand takes the mean of the data. The smallest change, but loose corners and gaps inside
   a stand vanish.
2. **A value at every place**: the stand keeps species and age, the data sets the density of each spot. **Chosen by the
   maintainer.** More work, because the density varies inside a stand.
3. **The random pattern scaled to the map's average**: robust against bad data, but a loose wood is not where the real
   one is.

## 5. The design

### 5.1 The files

A tree cover file is a GeoTIFF with one 8-bit band in EPSG:4326: 0 to 100 is the share of the ground under crowns in
percent, everything above 100 is **no measurement**. The project lists the files in order of preference:

```toml
[[sources.tree_cover]]
path = "treecover/eu_tcd_2018.tif"
attribution = "Generated using European Union's Copernicus Land Monitoring Service information, https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791; © European Union, Copernicus Land Monitoring Service 2018, European Environment Agency (EEA); changed by Náves"
licence = "Copernicus Land Monitoring Service data policy: full, open and free access (https://land.copernicus.eu/en/data-policy)"
low_growth = true

[[sources.tree_cover]]
path = "treecover/hansen_gfc_v1.13.tif"
attribution = "Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13; changed by Náves"
licence = "CC BY 4.0"
```

- `low_growth` (default `false`): the data also counts low growth, so where it has a measurement no belt is assumed (5.5).
- `non_commercial` (default `false`) as for imagery.
- At a place, the **first file that has a measurement there** counts. A map across the border of the EU data therefore
  uses both.
- A user can list a file of their own, for example from a national forest survey, in front of the others.
- Credits go to `ATTRIBUTION.txt` and `mod.cpp` the way the imagery's do. The exact wording is taken from the
  publishers' pages in the plan. A file that is listed but not used by any place is credited too.
- All quirks of a source are resolved when it is fetched. The build knows the format above and nothing about sources.

### 5.2 The fetch

`naves treecover fetch [dir]` fetches the window of the map (the one the land cover fetch uses, with its margin):

1. **EU**, from the image service `HRL_TreeCoverDensity_2018` at 10 m, nearest pixel, in pieces no larger than the service allows
   (15000 × 4100). A 0 counts as a measurement only if a value of 1 to 100 lies within 1 km (real); every other 0 becomes
   "no measurement". The window is fetched 1 km wider for this. If no value of 1 to 100 is left, the file is not
   written and not listed.
2. **Hansen**, always, because the belt uses it beside EU (5.5) and it is a download of a few MB.
   Only the rows of the window are downloaded, by range requests, from every 10° tile it touches. A pixel with a loss
   year becomes "no measurement", because the forest of the year 2000 is gone; the 1 km rule for a 0 applies as well.
   A tile that does not exist (404: sea, or beyond 80° N and 60° S) is no measurement.

- `--source eu` and `--source hansen` fetch only the one named. The default is both.
- If a source cannot be reached the command fails, says which source, and names `--source` as the way around it. It never
  quietly takes the worse data. Files already complete stay, `naves.toml` is changed only at the end.
- A file that is there and covers the map's window is not fetched again, `--refresh` does so and replaces it. After the
  area was moved or grown the file no longer covers the window and is fetched again without being asked.
- The EU service is asked only for maps that touch its extent (27.0 to 72.4° N, 32.0° W to 46.3° E).
- `naves fetch` and the editor's **Get missing data** get tree cover as a further kind of input, after the land cover,
  with the behaviour of the others (one failure does not stop the rest).
- Answers are untrusted: size limits, `https` only, checked sizes and offsets, atomic writes, as in the other fetches.

### 5.3 The measured cover of a place

The build reads the files on the cells of the forest raster and smooths them: the cover of a forest cell is the mean of
the measurements in a disc of 50 m real across, **over forest cells only**, so that a meadow beside a wood does not thin
its edge. A cell counts as measured if at least half of the forest cells in its disc have a measurement; otherwise it is
random (9.9). Where the outline says forest, the cover is at
least 10 %, except in the last stretch below the tree line (250 m on the alpine profile) and above it, where it may go to 0.

The result is one byte per cell. It is a function of the files, the outline and the place only, so a rebuild repeats.

### 5.4 From cover to trees

At a measured place of the `forest` fill:

- **Closed to loose (cover above about 60 %)**: the closeness follows the cover, `k = sqrt(C / cover)`, kept between 0.65
  and 0.85, the range of 9.9. `C` starts at 0.45, from the measured results of 9.9 (k 0.75 on average gave 73 % cover).
- **Open (below about 60 %)**: `k` stays 0.85 and trees are thinned by the share that is missing, in
  clumps. Open woods then have groups and gaps; a larger `k` would space the trees like an orchard. The clumps come from
  a seeded noise of their own with a wavelength of about 30 m real: the noise of the tree line (120 m real) would move the
  cover of a whole hectare away from the data. Patterns larger than 50 m are the data's, not the noise's.
- The two parts meet without a step at the cover that `k` 0.85 really gives. The plan measures this curve on synthetic
  forests of spruce, beech, oak and a mixed stand, and sets `C` and the meeting point from it.
- Cover above what the game's crowns can reach (about 75 %) gives the closest stand.

What the data already contains is not applied a second time at a measured place:

| Rule | At a measured place |
|---|---|
| random closeness and `density_variation` | not used |
| thinning of cold and dry climates | not used |
| lower limit of 50 % cover | does not apply: a wood measured at 35 % gets 35 % |
| thinning towards the tree line, in clumps | not used |
| half density from 35 degrees | not used |
| closest spacing of the dense conifer stands below the tree line (9.6) | not used, the data gives the closeness |
| where those stands are and what grows in them, also in their edge and undergrowth | used, from the noise as before |
| `[vegetation] density`, a band's `density` | used, on top of the data |
| species, leaf type, age, size limits at the tree line | used |
| slope limit of 45 degrees, earthwork, keep-free distances, soft edge | used |
| a project's own `[[fill]]` `forest` | keeps its fixed spacing and density, the data is not used |

### 5.5 The dwarf-pine belt

**Where EU has data** (a file with `low_growth`) the belt follows the measured cover, up and down. It is the larger of the
values of all files at the place, because EU misses some dwarf pine that Hansen has. The cover is the mean of the 50 m disc over
all ground, not only forest cells. The heights of the belt stay those of the bands.

A 0 more than 1 km from any tree is "no measurement" in the file (5.2), which high ground often is. For the belt such a
place counts as 0 if a measurement lies within 5 km.

**Where only Hansen has data** the belt is assumed from the highest trees:

- The *tree limit* of the map is found as in section 3, on the cells without EU data. The highest trees become the tree
  line: the top band with trees ends there (it is stretched or cut), and the belt begins there.
- The assumed cover is 30 % at the limit and falls evenly to 0 at 150 m real above it. A seeded noise (about 150 m real)
  multiplies it by 0.5 to 1.5, so that the belt is patchy and its upper edge wanders. Where Hansen has more, its value counts.
- The limit is used only if it is a real one: at least 100 m of height lie above it on the map, with trees on less than 10 % of that
  ground, and it is no more than 400 m below the profile's tree line. A hill with a meadow on top is no tree line. It may be
  any height above the profile's line (the Rocky Mountains). Otherwise the profile's line and belt stay.
- A project with its own `[[vegetation.band]]` keeps its bands.
- The bands are one table for the whole map, so on a map across the EU's border they move only if EU data covers less
  than half of it.

**Without data** the belt keeps the noise of 9.6 and 9.7.

In all measured or assumed belts, 60 % or more is a closed thicket (on the profiles that have thickets) and less gives
patches that cover that share of the ground, instead of the profile's fixed share (70 % on the alpine one). At 0 only the
few single trees of the Kampfzone stand. The grounds on which the belt may grow stay as they are.

In the Berchtesgaden example the belt becomes mostly rock and grass, as in reality. The dense dwarf pine lies between 1400
and 1800 m, below the belt's 2000 m: it becomes forest of the density measured, with the trees of its altitude band.

### 5.6 Report and messages

- `report.json`, section `vegetation`: `density_measured_share` (share of the forest cells that are measured) and
  `density_by_source` (share per listed file).
- A listed file that is missing or unreadable stops the build with an error that names it, like a land cover file.
- A project with forest and no tree cover file builds without a finding; the log says once that the density is random
  and names the command.

## 6. Constraints

- `AGENTS.md` holds: test first, no network in tests, no panics on file contents, reproducible output, crate review before a new
  crate or feature. Hansen's strips are LZW: the `tiff` crate that is already used can decode them with its `lzw` feature,
  which needs the review and a word in the commit.
- The vegetation stage is still switched off. This work does not switch it on; the fetch works regardless.
- Building the example at `terrain_size` 2048 with the vegetation takes at most 10 % longer than without the data.
- User manual (vegetation, project file, CLI, credits, troubleshooting) and `CHANGELOG.md` change in the same commits.

## 7. Testing

- Fetch, against a local fake server: pieces of the EU window, range requests of Hansen over one and two tiles, a 404 tile, a
  server that ignores the range, a 0 far from and near to a value, loss years, a source that fails, `--source`, `--refresh`.
- Reader: values above 100, two files in order, a border through the map, a damaged file. It gets a fuzz target if it is a new parser.
- Cover, on synthetic forests of at least 1 ha real away from the edge: measured 35, 50 and 70 % give a planted crown
  cover (overlaps counted once) within 10 points per hectare; 90 % gives at least 65 %.
- A step from 80 to 40 % inside one stand shows in the trees within 50 m real, and the species mix of the stand does not change.
- A meadow beside a wood does not thin the wood's edge. A half-measured map is random in the other half.
- No tree cover file: the plants are the same, byte for byte, as before this feature.
- Belt: 60 % and more gives a thicket, 20 % gives patches on about 20 % of the ground, a 0 near a measurement gives none; no
  data at all keeps the noise; the larger of EU and Hansen counts.
- Assumed belt: a synthetic mountain with trees up to 1700 m and up to 2600 m gets its belt right above them, about 30 % at the
  bottom and none 150 m higher (plus the noise); a wooded hill, a hill with a meadow on top and own bands change nothing.
- By hand, in the game (`tools/ingame-check`, Berchtesgaden): one loose and one closed wood beside the aerial photo, one
  place near the tree line, and the frame rate at the sites of the stands work.

## 8. Left to the builder

Module and type names, how the smoothing is computed, whether the range reads use an adapter for the `tiff` crate or
parse the few tags needed, how the spacing code learns that a place is measured (the closeness is already asked for per
place in `spacing_at`), and the split into commits.

## 9. Designer's calls to check

These are my proposals, not decisions of the maintainer:

1. The 50 % lower limit applies to random stands only (told to the maintainer on 2026-12-22, no objection).
2. Places felled since 2000 are random where Hansen is used (likewise). The EU data shows 2018; later storms and bark beetle
   are not in it.
3. In the belt the data replaces the fixed share of patches, up and down (from the maintainer's remark on the area above
   1800 m); a 0 counts there up to 5 km from a measurement.
4. At least 10 % cover wherever the outline says forest, but not near and above the tree line.
5. A failing source stops the fetch instead of falling back to the other.
6. Dwarf pine below the tree line grows as normal forest. Telling it from trees would need a height source, and the only
   detailed one has the holes of section 3.
7. The numbers: 50 m smoothing, 30 m clumps, 60 % for thickets, 1 km for a real 0.
8. The data never changes species, not even in the dense conifer stands below the tree line: they stay where the noise puts
   them, and only their closeness is measured.
9. The assumed belt: 30 % at the tree limit, gone 150 m above, noise of 0.5 to 1.5. The measurements would allow about 5 %; I
   took more because EU misses dwarf pine. To be judged in the game.
10. On maps with only Hansen the tree line itself moves to the highest trees, which also raises or lowers the forest's top.

## 10. Changes after the maintainer's answers (2026-12-23)

They replace what sections 5.3 to 5.5 say where they differ. The numbers are first values, to be judged in the game.

1. **Floor.** The 10 % floor counts only within 25 m real of the edge of the forest outline, where a 10 m pixel misses narrow
   woods and tree rows. Further inside the data counts as it is, down to 0.
2. **Patches of the belt.** Every patch that is no thicket gets a factor of 2.4 to 4.8 on its plants (2 to 4 at first), from the seed and the
   place, so that neighbouring patches differ. Patches are thresholded noise and have no identity, so the factor belongs
   to a cell of an irregular grid of about 80 m real; a patch that crosses a cell border has two factors. Places where the pines then stand too
   dense to walk through are fine (maintainer): the plants are not capped or thinned for walkability, they stand
   closer and their crowns may overlap. The share of the ground in patches does
   not change, nor do thickets and the single trees of the Kampfzone. Towards its edge a patch thins (game check: a hard
   line of full density against bare rock): over about 15 m real the chance of a plant falls evenly from 1 to 0.2 at the
   edge. The distance to the edge is estimated from how far the patch noise lies above its threshold, by its slope at
   the place. The factor range was raised with it, so that the mean number of plants in the patches stays about the same
   (9 % more on the alpine default belt).
3. **The line for sizes.** Sizes and pines follow the *size line*: the highest trees of the data (5.5, also where EU
   covers the map) if they lie below the tree line of the bands, else that tree line. The bands and the belt stay
   where they are. A project with its own bands uses their tree line.
4. **Sizes** (alpine profile, with and without data). No tree of size 3 in the last 250 m real below the size line, only size 1
   in the last 200 m and above it (100 m at first; the game still showed middle-sized trees where the aerial photo has
   small ones). From 250 to 800 m below it, the chance that a tree of size 3 may stand rises evenly from 0
   to 1; a tree that may not becomes one of size 2. The spacing follows the crowns as before, so smaller
   trees stand closer and the cover stays that of the data. Where only size 1 may stand, the least distance between two
   trees is 2 m instead of 3 m (game check): crowns about 3 m wide cannot cover the ground 3 m apart. Those places are
   filled a second time, after all others and with candidates of their own, so that no tree elsewhere in the tile
   moves for them; a tree of the second pass can block a place in the first pass of the next tile.
5. **Pine high, spruce low** (temperate default bands with the alpine profile only). In the last 500 m below the size
   line a needleleaved tree becomes a pine (`pinussylvestris`) with a chance that rises evenly from 0 to 0.8 at the line. An OSM
   species or a project's own bands win.
6. **Europe.** The default bands are defined for Europe. A map whose centre lies outside a rough outline of the
   continent (with the British Isles, Iceland, the Caucasus' north side and up to the Urals) and that uses the default bands gets a
   warning that species and heights are Europe's and that `[[vegetation.band]]` sets others. A map without any ground
   below the tree line and without tree cover data gets a warning that no forest grows and that `naves
   treecover fetch` helps. Both are warnings of the build, only when the vegetation stage runs, and nothing else changes.
