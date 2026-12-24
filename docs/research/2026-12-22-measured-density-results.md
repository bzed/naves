<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Measured forest density: results on real maps

Task 9 of the measured forest density plan. Code of 6ec1a647 (the plant counts with Hansen alone are those of
5371162b), `VEGETATION_ENABLED` switched on locally only (never committed). Berchtesgaden example, `terrain_size`
2048 (map 8192 m, scale 1:2), `[vegetation] seed = 0`, `density` 1.0. "EU" is the Copernicus tree cover density 2018,
"Hansen" is Global Forest Change v1.13. One machine, shared with other builds.

## Results

- **Planted cover follows the data.** Per real hectare of forest, 400 to 1800 m, measured cover up to 75 %: the
  median difference is -0.038 with EU and Hansen (-0.054 with Hansen alone). The target of 0.10 is met.
- **Cost is within the target.** The vegetation part takes 34.6 s with both files against 32.5 s without (+6 %,
  the target is 10 %). Peak memory is unchanged.
- **Belt:** the code puts the patches on the share of the allowed ground that the design asks for. The crowns inside
  a patch cover only about 16 % of it, so the belt's crown cover is far below the data's cover (see *The belt*).
- **In the game:** dense and loose places differ as in the data. Dense dwarf pine comes out as an ordinary spruce and
  larch wood, and the trees at the upper tree line are much larger than the aerial photo suggests.
- **Frame rate:** the deep lows of the earlier run at density 1.0 (82 and 51 fps) did not return; some views are a
  little below both earlier runs (one run).

## Plants, time, memory

| | without files | Hansen | EU and Hansen |
|---|---:|---:|---:|
| Plants | 933 159 | 767 819 | 718 000 |
| `forest` | 352 629 | 425 508 | 386 650 |
| `forest_edge` | 157 619 | 153 288 | 157 993 |
| `undergrowth` | 75 476 | 73 712 | 75 025 |
| `scrub` | 85 916 | 79 041 | 86 967 |
| `dwarf_pine` | 256 105 | 31 105 | 5 933 |
| `density_measured_share` | | 0.970 | 1.000 |
| `density_by_source` | | Hansen 0.964 | EU 0.99993, Hansen 0.00007 |
| `tree_limit_m` | | 1900 (the tree line moves) | none (EU covers more than half, the tree line stays) |
| Vegetation part | 31.7 to 33.4 s | 33.1 to 34.0 s | 34.6 s |
| Peak RSS | 4.1 GB | 4.1 GB | 4.0 GB |
| Whole build | 896 to 919 s | 900 to 913 s | 1025 s with the real binarize (about 110 s of it) |

By altitude band (EU and Hansen): below 800 m 135 478, 1400 m 364 080, 1800 m 181 957, 2000 m 26 794, 2300 m
9 691. The builds without the real binarize used a stub, so only the EU build's total includes binarizing.

## Planted crown cover against the data

Crown circles rasterised on a 1 m grid, per real hectare with at least 90 % forest of which 90 % is measured;
`forest` fill only. EU and Hansen, measured cover up to 75 %:

| Real height m | hectares | data median | planted median | median difference | within 0.10 |
|---|---:|---:|---:|---:|---:|
| 600..800 | 344 | 0.675 | 0.602 | -0.048 | 64 % |
| 800..1000 | 495 | 0.649 | 0.547 | -0.071 | 57 % |
| 1000..1200 | 611 | 0.651 | 0.564 | -0.059 | 62 % |
| 1200..1400 | 614 | 0.654 | 0.571 | -0.044 | 64 % |
| 1400..1600 | 754 | 0.633 | 0.586 | -0.027 | 75 % |
| 1600..1800 | 503 | 0.535 | 0.524 | -0.006 | 83 % |
| 1800..2000 | 27 | 0.263 | 0.248 | -0.025 | 89 % |
| **400..1800** | **3346** | **0.638** | **0.568** | **-0.038** | **68 %** |

Above about 80 % the crowns saturate near 0.80 (the closest stand). With Hansen alone the shortfall came mostly
from steep ground (at 60 to 75 % cover, -0.13 on hectares with more than a fifth at 35 degrees or more, against -0.036
on flat ones); the slope rules are the likely cause, not checked apart.

## The belt

Question: at 1900 to 2000 m with Hansen alone the dwarf pine's crowns cover 2.25 % of all ground, while the belt
cover there averages 21 %.

Ground at 1900 to 2000 m (1491 real ha):

| | Hansen | EU and Hansen |
|---|---:|---:|
| Ground in the belt's band (the wander and aspect of the tree line put the rest into the forest band or above all bands) | 67.9 % | 21.2 % |
| Ground on which the belt may grow (of all ground; 65 % of all ground is rock, which counts up to 35 degrees) | 47.5 % | 13.5 % |
| Belt cover on that ground, mean | 18.6 % | 0.7 % |
| Share of that ground in patches or thickets | 19.6 % | 0.7 % |
| Crown cover of dwarf pine inside patches (thickets 46 and 36 %, other patches 14 and 7 %) | 16 % | 15 % |
| Dwarf pine crowns on all ground | 2.25 % | 0.12 % |

**The code does what design 5.5 says; it is not a bug.** Patches cover the share of the allowed ground that the
cover gives (19.6 % against 18.6 %). The crowns fall short because a patch is not closed: the preset is 400 plants
per map hectare of bushes about 0.9 m in crown radius (at 1900 m 288 per map hectare of patch ground were counted),
and only a cover of 60 % or more gets the denser thicket. Patches explain about 1.5 of the 2.25 %, the rest are the
single small trees of the *Kampfzone* outside them. So 21 % of cover in the data becomes patches on a fifth of the
open ground, and crowns on about a sixth of those.

With EU the belt of this example is bare, as the data says: 0.1 to 0.4 % crowns, mostly the single trees.

By height (all ground; the belt cover counts only in the belt's band):

| Real height m | forest (Hansen) | belt cover, Hansen | dwarf pine crowns, Hansen | belt cover, EU | dwarf pine crowns, EU |
|---|---:|---:|---:|---:|---:|
| 1700 | 20.9 % | 43.9 % | 0.05 % | 32.7 % | 0.00 % |
| 1800 | 6.4 % | 32.6 % | 0.77 % | 13.4 % | 0.00 % |
| 1900 | 2.1 % | 20.7 % | 2.25 % | 4.1 % | 0.12 % |
| 2000 | 0.5 % | 6.4 % | 1.05 % | 1.4 % | 0.37 % |
| 2100 | 0 % | 1.2 % | 0.05 % | 1.0 % | 0.22 % |
| 2200 and up | 0 % | up to 0.6 % | 0 % | up to 0.6 % | up to 0.03 % |

## In the game

One real build (binarize under Proton) with EU and Hansen, `tools/ingame-check` (its camera mod logging the frame
rate, overhead camera 30 m up as in the vegetation check, 3840 x 2160, sound off), eye level and overhead. The first
start worked. Pictures, with an aerial photo (Bavarian DOP40, snowy at height, 160 m real, turned to the view) beside
each, are in `/var/tmp/naves-density9b.bgma6R/compare/`, all sites in `game-eu/`; they hold game and imagery data and
are not in the repository. `/var/tmp` is cleaned after 30 days.

| Site (map x, z) | Height | Data cover at the site (128 m around) | Planted crowns |
|---|---:|---:|---:|
| Loose wood (2080, 5536) | 1059 m | 26 % (46 %) | 49 % |
| Closed wood (7520, 6880) | 1112 m | 100 % (99 %) | 82 % |
| Tree line (5088, 416) | 1799 m | 49 % (38 %) | 52 % |
| Dense growth, dwarf pine (4896, 480) | 1606 m | 76 % (76 %) | 73 % |

- **Loose wood:** reads as loose: single beeches, spruces and larches around a large opening, young plants in it.
  The photo shows a young wood with gaps that looks fuller than the game; at the camera's spot the data is only 26 %.
  Looks wrong: the ground of the opening is a sea of brown leaf litter with a visible checkerboard of alternating
  squares, and a darker rectangle with hard right-angled edges. That is the ground's forest floor, not the trees;
  the cause was not looked into.
- **Closed wood:** reads as closed: a dense spruce wood with larch and broadleaved trees, ferns and young spruce
  below. From above the ground shows between the crowns, where the photo has none (82 % against 99 %, the known
  limit of the models). Low branches fill the eye view.
- **Tree line:** reads as a wood, not as a tree line. Full-height spruces and larches stand over a regular sprinkle of
  lime-green bushes; the photo shows small, low growth thinly spread on snow. Nothing thins the tree size here: the
  stage's rule forbids the largest size only within 150 m of the line (2000 m here).
- **Dense growth:** the photo shows mats of dwarf pine without long shadows. The game has a spruce and larch wood with
  trunks, ferns and young trees, open enough to walk through. The cover is right, the kind of growth is not (design
  call 6: dwarf pine below the tree line grows as normal forest).
- The game's trees wear autumn colours; the photo's are dark evergreen with snow, so colours cannot be compared.

**Frame rate** (median of the 64-frame averages, eye / overhead, `fpsstat.py`; sites 1 to 7 of the vegetation check's
`sites-veg2.json`, 4 to 7 are the views with the earlier lows). One run, so differences of 20 % say little. The earlier
figures are from the vegetation note's runs at densities 1.0 (864 000 plants) and 0.5 (438 000), on an older build of
the map and with game sound on; the load from other builds was not controlled in either.

| Site | now | earlier 1.0 | earlier 0.5 |
|---|---|---|---|
| 1 | 225 / 231 | 186 / 186 | 194 / 201 |
| 2 | 153 / 141 | 123 / 161 | 152 / 194 |
| 3 | 191 / 205 | 223 / 233 | 222 / 207 |
| 4 | 147 / 224 | 82 / 243 | 167 / 241 |
| 5 | 190 / 194 | 144 / 226 | 244 / 242 |
| 6 | 152 / 177 | 158 / 105 | 169 / 213 |
| 7 (meadow) | 173 / 195 | 51 / 177 | 198 / 196 |

The lowest 64-frame window at sites 4 to 7 is 125 fps (site 7, eye); the four new sites are at 213 to 244 fps.

## Method and limits

- The numbers per hectare and for the belt come from a temporary hook that wrote the plants and per-cell grids
  (never committed). The hectare comparison is 9a's script; the belt's ground, patches and crowns are per 8 m cell.
  A transition between bands is drawn per plant, so shares per cell are approximate there.
- The Rocky Mountains check (Hansen alone, without the game) is from the first part of this task: tree limit 3600 m,
  one larch and spruce band from 1800 to 3600 m, 634 133 plants against none without the file, planted against data
  -0.044 median; 3400 to 3600 m -0.085.
- The game check covers one map with EU. No belt site, no map with the assumed belt (Hansen alone) and no
  Rocky Mountains map was looked at in the game. Positions were picked from the data, one place each.

## Open for the maintainer

1. **30 % of the assumed belt** (maps with Hansen only). It gives 21 % belt cover at 1900 to 2000 m here, but 2 %
   crowns. *Decide:* keep the figure? *Recommendation:* keep it, decide point 2 first, then look at such a map in the
   game.
2. **Patches are thin inside.** *Decide:* shall a patch read as closed bush (about four times the plants, at a cost in
   frame rate) or stay as open scrub? *Recommendation:* try twice the plants in a patch in one game check before
   choosing; do not change the patch share.
3. **The bare belt of the example** (EU). *Decide:* is rock and grass with single trees right above 2000 m?
   *Recommendation:* yes, as you know the area; look once from the ground, this check did not.
4. **The 10 % floor** inside the forest outline. Where the data says under 10 %, about 3 points more are planted
   (35 hectares; most likely the floor). *Decide:* keep it? *Recommendation:* keep.
5. **EU leaves out dwarf pine and green alder** where 10 m imagery shows no tree cover, so an EU 0 high up can still be
   dwarf pine. *Decide:* accept a bare belt there, or take the assumed belt on top of EU? *Recommendation:* accept;
   revisit if a place you know is bare in the game and green in reality.
6. **Dwarf pine below the tree line is a wood in the game.** *Decide:* leave it (design call 6), or plant low bushes
   where a rule can tell (there is no height source)? *Recommendation:* leave it for the switch-on and record it as a
   limit; a rule by height band would turn real woods into bushes.
7. **Tree sizes near the tree line.** *Decide:* should trees get smaller towards the line also where the data sets the
   density? *Recommendation:* yes, look at it before the switch-on (smaller size classes in the last 250 m).
8. **Share-alike hint.** The build prints its share-alike line only for non-commercial satellite images. Neither fetched
   tree cover source is share-alike, and each file's licence is listed in `ATTRIBUTION.txt`; a user's own share-alike
   file gets no hint. *Decide:* add one? *Recommendation:* no.
9. **A map wholly above the profile's tree line has no plants without data** (Rocky Mountains: none without the file,
   634 133 with it). *Decide:* handle it before the switch-on? *Recommendation:* at least a warning in the build.
10. **One larch and spruce band from 1800 to 3600 m** where the tree line moves far up. *Recommendation:* accept for
    now; finer bands belong to the climate work.
11. **Planted cover falls short on steep ground** (0.10 to 0.15) **and near a moved tree line** (0.085 at 3400 to
    3600 m, small crowns). *Recommendation:* accept; both come from rules that are meant to act.

## The maintainer's answers (2026-12-23)

1. The assumed belt stays at 30 %, after the pictures of the denser patches.
2. Patches get two to four times the plants, random from patch to patch; pictures of it. Not urgent.
3. Bare rock and grass above the forest is right for the example; around there it begins at about 1700 m.
4. The 10 % floor: less can be right, above all in the middle of a forest. (Small conifers stand close, tall trees with
   wide crowns stand loose.)
5. EU 0 stays bare.
6. The lower the ground, the larger the trees: pine in the higher parts, spruce in the lower ones.
7. Trees get smaller over the last 250 m below the tree line, also where the data sets the density.
8. No share-alike hint.
9. A warning. The present bands are defined for Europe; a map outside Europe gets the warning also at the same heights,
   because it needs other vegetation.
10. One band up to 3600 m is accepted for now.
11. The shortfall on steep ground and near a moved tree line is accepted.

The rules that follow from this are in section 10 of the design (`2026-12-22-measured-forest-density-design.md`).
