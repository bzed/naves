<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Buildings

> **Not switched on yet.** The building stage is built, but it is off in this version (`BUILDINGS_ENABLED` is `false`
> in the code): a build places no building, and the map is what it was without the stage. The edits and wishes of
> buildings in `edits/objects.toml`, if a project has any, wait in the file, and the build says how many. This page
> documents what the stage does.

Náves builds the buildings that OpenStreetMap has, with the models of the game. It places them after the roads, the rails,
the waterways and the lots, and before the power lines and the plants, on the finished terrain.

Distances on this page are metres on the map unless they say *in reality*. At a horizontal scale of 1:2, 60 m on the map
are 120 m in reality. Buildings keep their real size at every scale, so the sizes and areas of buildings are real ones.

## What is built

Every building of OpenStreetMap becomes the smallest rectangle around its outline, shrunk evenly to its real area. A
building under 12 m² is left out, and so is a roof, a carport, a construction site and a `building=ruins` that has no
castle tag.

Buildings whose middles are at most 51 m apart in reality, directly or through others, are one group. What the group is
decides whether it is built:

| The group | What you get |
|---|---|
| 1 or 2 buildings | each of them, alone |
| 3 to 8 | a farm or a hamlet: every building of it |
| 9 to 60 (a village) and more (a town) | its buildings by the density below: the least crowded ones first, the landmarks always. The main buildings stand in rows along their streets, what no street takes stands in the yard, and the sheds behind the buildings they belong to (below) |

| The building | What you get |
|---|---|
| a railway station, also one out of use | the game's big or small station, by its size |
| a ruin that was no castle (`historic=ruins` or `ruins=yes`) | nothing: it gets no model on purpose |
| a castle or a palace | the game's castle models, or town houses for a palace (below) |

## Which model a building gets

**What OpenStreetMap says it is** decides first: `building=church` is a church, `amenity=school` a school,
`building=garage` a garage. A tag that names one special thing — a hut for hikers, a railway station, a place of worship —
counts before one that says only the shape (`yes`, `house`, `detached`) or what else goes on there (a restaurant, a shop). Where its own tags say nothing, what is inside it (`shop`, `office`, `tourism`), then the
land use around it (`farmyard`, `industrial`, `retail`, `residential`), then its group and its size: on a farm the
largest building whose tags do not decide becomes the farmhouse and the others a shed, a workshop or a barn; alone it is
a hut under 40 m² and a house above, but a barn from 250 m² where farmland or a farmyard is within 100 m in
reality. A home for the old, a day nursery or another social building is a large house of its place.

**Then what the model is made for and where it may stand.** Some models are made for one thing: a radio station, a petrol
station, a fire or police station, a hospital, a quarry, a mine, a cement or coal plant, a power station, a railway
station. They stand only for a building that is that, by its own tags, by something inside it or by the area around it,
and never because their size happens to fit. The cabins of a holiday camp stand only in the forest and in the mountains,
where fewer than four other buildings are within 130 m, and on a camp site; in a village or a town a small hut becomes a
shed or a small wooden house. A **hut for hikers** (`tourism=alpine_hut` or `wilderness_hut`) is such a cabin up to
120 m² and a large wooden house above, never a town house, a shop or a shed. A building is *in the mountains* where the
ground within 500 m in reality rises or falls by 150 m or more.

**Then the climate.** A dry map (`climate = "dry"`) has the houses of the Nasdara DLC, which its ground needs already: flat
roofs and plaster, mud brick on farms and in the mountains, and its police, fire and petrol stations. The wooden and
brick houses of the other maps do not stand there, only the plain town houses where Nasdara has none of the size. No other
map has anything of Nasdara.

**Then the height.** A building gets at most one storey more than its `building:levels` says. Without that tag it gets as
many as the middle one of the tagged buildings within 200 m in reality has, where there are three at least; else two, or
three in a town. Halls and barns in a village are at most 9 m high and in a town 12 m (with `building:levels`, 4 m for each
of those storeys if that is more, and then also on a farm and alone). Where the game has nothing that low, the lowest is taken. Churches, castles, schools, clinics, stations and
the plant of a works are as high as they are.

**Then the size**: a model fits when its longer and its shorter side are 0.7 to 1.25 times those of the real building.
Among the models that fit, the size counts most; the storeys that `building:levels` says, a house that can be entered,
loot in the mission's `mapgroupproto.xml` and a style that suits a farm or a single house count as well.
On a slope the ground that falls under a model counts against it, beyond one metre or the depth of its foundation: a
smaller model, down to half the sides of the building, or one on a cellar then wins over a large one that would need a
hole in the hill. A **landmark** (a church, a chapel, a castle,
a school, a hospital, a town hall, a fire station, a hotel, a supermarket, a department store, a mall, a police station, a
clinic, a pharmacy, a petrol station, a library, a theatre, a cinema, a museum, a named mountain hut) takes the best model
of its category whatever its size, one made for what it is (a police station) before others; a railway station takes the
size that is nearer. A hotel counts as one only where it stands alone or on a farm: in a village or a town
it is one more house that may go where the points of interest need the room, unless something else makes it a landmark
too (`historic`, a supermarket inside it). Only a school and a clinic do
not take a model of any size: theirs covers at most twice the ground of the real building. Where the install has none
that small, they take one of a category near them or a large house (a school an office building), so that a small school does not use up
the room of the houses around it; where that has none either, the best of their own. A landmark is a building that should stay: it is placed before the others of its
group and it may cross any road, where an ordinary building crosses none but a small one. Where nothing fits, the nearest size of the category is taken. A category the install has no
model of takes those of a category near it (a school those of an office building). Where the model finds no place, smaller
ones of its category are tried, down to half the sides of the real building, before the building is dropped.

**Castles and palaces** are no ordinary building. A building with `building=castle` or `palace`, `historic=castle`,
`manor`, `palace`, `fort` or `tower_house`, or a `castle_type`, is one, and its look wins over a school or a hotel in
it; a church, a chapel, a station, a barn and a shed stay what they are. It is a **castle** when it is a ruin,
a `fort` or a `tower_house`, or when its `castle_type` is another than `stately`, `palace` or `manor`, and takes one of the
game's medieval castle models. Everything else is a **palace**, also a plain `historic=castle`: from
1500 m² it becomes a row of two or three town houses standing wall to wall with their fronts in one line, a smaller one a
single small town house.

**The houses of a place fit together.** The game's houses come in families: wooden ones, painted ones, plain ones with a
red roof, and ones of brick and plaster. A village has one of the first three, and a town one for every 240 buildings or so
that lie together. Where a fifth of the houses say in OpenStreetMap what they are built of (`building:material`) or that
their roof is red (`roof:colour`), they decide the family; else the seed draws it, wooden houses more often where most of
the place is higher than 600 m in reality or in the forest. Houses of brick and plaster are the guests everywhere: the
inns, the shops and the largest houses get them, at most a quarter of the houses of each quarter (about 60 buildings that
lie together, with no main road or river between them), and a few that are far larger or smaller than every house of the family.
Where town houses stand wall to wall, those are the guests of the quarter instead. A farm and a single house take the
family of the nearest village or town, and only an inn or a shop there is of brick. The family comes before the exact
size: the house of it that is nearest in size is taken before one of another family, also where it does not fit, and a
building that finds no place is tried again only with smaller houses of its family or of that of the place, unless it is a
landmark. In a dry map the only family is that of the flat roofs.

**Variety**: where one of the three nearest buildings already has the same model, another one of the same family that fits
the building or is of nearly the same size (within 10 %) is taken if there is one; for a building that no model fits, one
that is not much further from its size. Landmarks, row houses, castles and palaces may repeat.

## Where it stands

A building stands as near to its place on the map as it can, **at most 60 m away**, a landmark no further. It moves
only as far as it must: buildings push each other apart before one of them is dropped, and what is left of a conflict
goes by importance, the less important building first. It stays on its own side of a road, but for two exceptions. A
**landmark** for which nothing on its own side takes it, with none of its smaller models either, takes the nearest free
place across **any** road, a main road too, before the other buildings of its farm or hamlet are placed. **Another
building** crosses a small road only, and only at the very end, after every farm and single house of the map stands: it
then takes the nearest free place across that road. Neither exception moves a building that stands without it.

A single building, or one of a farm or a hamlet, that stands **at a road** in reality — its wall at most 10 m in reality
from the edge of one — stands at a road on the map too. A single one is first looked for a place along that road, on its
own side, as far from it as in reality (held between 2 and 10 m, 3 and 10 m at a main road), the nearest to its own place
first; where the road ends, also round its end. If that road was not built, the nearest one that was within 60 m takes its
place. Of two single buildings that stand together a landmark has the first choice, then the more important one. A
farm keeps the shape of its yard instead: each building is looked for a place around its own. Where that finds nothing,
a place near a road counts more than one in the field, and a building that would stand **more than 10 m further from every
road than in reality** (or than its own place on the map does) is dropped rather than left alone in a field. A landmark is
never dropped for that. A building that stands at no road in reality takes the nearest place around its own, wherever the
roads are.

A building keeps its distance, wall to edge:

| From | Distance |
|---|---|
| a small road, a bridge deck | 1.5 m |
| a main road (a motorway, trunk, primary or secondary road) | 3 m |
| a rail bed | 6 m |
| water | 3 m |
| a lot, a model you placed | 1 m |
| another building (row houses: 0) | 4 m |

A footpath is only painted on the ground and keeps no building away: a house may stand on one.

**It is always upright.** Its doors face the street where they can: of the ways a model can stand, the one that puts the
widest door on the ground floor towards the road wins, then one that keeps its long side as it is in reality, then one
with free ground in front of its doors. On a farm the doors face the yard, the middle of the group or the road. The
**2 m in front of every door** stay free of buildings.

### Villages and towns

The main buildings of a village or a town stand in **rows along the streets**, the sides of the main roads first and
then the other sides. Each house stands square to its road at its own foot point, 2 to 10 m from the edge of the road (3
to 10 m beside a main road), with its doors towards the street. A house that finds no room where the row puts it is tried
at another place along the same street, up to 60 m from its foot, and then as a smaller model; only when none of that
takes it does it go. What no street takes — a main building more than 40 m from the edge of a road, or one whose street
was not built — stands in the **yard** of its block, up to 60 m from its place.

**At a scale under 1:1** the streets of the place are fewer (see [below](#what-else-changes-on-the-map)), and an ordinary house stands at a
street that stays or not at all: none stands in a yard. A house whose street went may stand at the next one, up to 60 m
on the map from its place. Where a chosen house finds no ground, a smaller one that the density had left out stands
instead.

An **outbuilding** — a shed, a garage, a workshop — belongs to the nearest main building of its group that stands,
within 40 m of it, and stands **behind** that building, on the side away from its road: its walls run with the walls of
that building, it keeps the same 4 m from it as any two buildings, and no corner of it ever comes nearer to the road than
the front wall of its main building. Beside a main building that does not stand it is left out.

**A town keeps a smaller share of its houses than a village of the same ground.** What is chosen is a share of the ground
its buildings cover (`density`, 0.155 by default), and a town covers far more of its ground than a village does — about
56 % against 43 % — so the same share takes a smaller part of them: of a town's built ground about a quarter stays, of a
village's about a third. What is left out is what stands crowded: a main building goes only while another one or a
landmark stands within 10 m of it, so a loose settlement loses nothing whatever the formula says.

## The ground under it

The height of a building is chosen so that the ground stays 0.2 m below its floor (0.02 m in a barn, a shed and the
like), its foundation reaches 0.2 m into the ground, and no door gets a step of more than 0.4 m unless the model has
stairs of its own there.

Where the ground leaves no room for that, the ground under the building and 1.5 m around it is shaped, with a slope of
at most 1:1.5 back to the terrain, at most 40 m out. **No vertex ends more than 2.5 m away from the terrain as it was:**
4 m for a landmark and for a building you placed. Ground under a road, a rail, water, a lot or a model you placed is
never touched, and the terrain is not changed anywhere else.

The game's sea lies at 0 m on every map, and its tide and waves reach 1.75 m. No building is put on ground lower than
that.

A building that finds no height within that is dropped. One **you placed is never dropped**: where no height satisfies
the bounds, it stands just high enough that no ground shows inside, with a step or a foundation in the air, and the
build tells you.

## What else changes on the map

- **Farm roads become gravel**: in a farm or a hamlet, the `service` roads and the small streets that end there are laid
  with the game's 6 m gravel pieces. A road that goes on to another place keeps its surface.
- **Fewer streets where the map is smaller than reality**: at a scale under 1:1 a village or a town has less ground but
  the same streets, so they would lie denser than in reality — at 1:2 twice as many street metres per hectare. There the
  build chooses the streets anew. The main roads, the roads that go through and the streets you hold stay, and they stay
  joined. Every farm and every landmark gets one street to it. Then the place gets the streets with the most houses along
  them, until it has 1.15 times the street metres per hectare it has in reality. No street runs for long less than 30 m
  beside another one, and every street that stays leads to a road that leaves the place. The other streets, their
  driveways and most footpaths are left out. A village whose through road takes all of that gets no other street for its
  houses. At 1:1 and above nothing of this happens.
- **Service roads and driveways go with their buildings**: a service road goes unless it serves a building that stands,
  leads to a lot, has a driveway that stays, or joins two roads no other paved road joins; a dead end is cut back to the
  last building it serves. A driveway (a painted path) stays up to a building that stands and **ends at its wall**.
- **Plants, forest objects, rocks and poles** keep off the outlines as built instead of the outlines of OpenStreetMap,
  and out of the **2 m in front of every door**.
- **Power lines** are built after the buildings: poles avoid the outlines as built, and **a wire keeps 1 m above the roof**
  of a building that stands. Where that is impossible, the build moves the pole, adds one or uses a taller one; a span
  that still cannot keep the metre gets no wires, and the build reports it.
- The terrain around a building that was dropped is ordinary ground of its area.

## Why a building is missing, and how to get it back

The build reports every building that does not stand, with its reason:

| Reason | What it means |
|---|---|
| `no_room` | there was no free place within its reach: the roads, the water, a lot or the other buildings leave none, or only one too far from the road it stands at |
| `no_height` | nowhere within its reach was ground that takes it (a steep bank, a cliff, the sea) |
| `no_model` | the install has no model of what it is, nor of a category near it. A ruin that was no castle is dropped this way on purpose |
| `density` | the density limit of its group left no place for it: a village or a town keeps about 15 % of its built-up ground covered |
| `user_deleted` | you deleted it |

The report lists them under `buildings.dropped_buildings`, one id and reason per line, and the landmarks by name under
`buildings.landmarks_dropped`. The build's findings say the same in words, for the ones worth a look (see
[Troubleshooting](troubleshooting.md#buildings)).

**To get one back**, ask for it in `edits/objects.toml` with its id: `building/way/<number>/0`, the number from its
address on openstreetmap.org. One wish per building, and the building then counts like a landmark: it is tried first,
its ground may be shaped by up to 4 m, and it is built in a village or a town too. It is placed at most 60 m from its
place, as far as a building that was not dropped; a landmark keeps its 4 m of shaped ground, wished for or not. The
report and the findings write an id as `way/1234`; the wish needs it as `building/way/1234/0`.

```toml
# a house of OpenStreetMap that the plan dropped, asked for again
[[wanted]]
id = 4
object = "building/way/1234/0"
by = "user"
```

Over [MCP](mcp.md) the same is `object_edit` with the action `wanted`, and in the editor it is the row of the building
under **Buildings not placed** with its button **Bring back** ([the GUI](gui.md#buildings-the-build-did-not-place)); the
build places it when the roads are generated again (**Ctrl+R**). A wish for a building that
OpenStreetMap no longer has is a warning of the build, and a building you have also moved is placed where you put it.

## Moving, turning, replacing and deleting one

A building is an object of the build like a road piece: `building/way/<number>/0` for a way, `building/relation/<number>/0`
for a relation, and slot 0. You can move, turn, replace and delete it in the
[editor](gui.md#changing-what-the-build-made) or with `object_edit`.

- A building you **moved, turned or replaced** stands exactly where you put it, first of all: it is placed before every
  other building, its ground is shaped by up to 4 m, and its neighbours make room for it. It is never dropped. Where no
  height satisfies the bounds it stands with a step or a foundation in the air, and the build reports it.
- **Moving or replacing a palace makes it one model**: a palace is a row of town houses, and a building you place is one
  model at one place. An edit of one part of a palace instead of the whole is not applied, and the build says so. In the
  editor a click on any part of a palace picks the whole building, so that the edit is the one of the building.
- A **deleted** building is not built, and nothing takes its place.
- A **replaced** building takes the model you name, at its own size. Any object of the game can stand there, but Náves
  knows the outline and the floor only of the buildings in its catalogue: any other object stands on the terrain as it
  is, no ground is shaped for it, and other buildings keep off only a square of 2 m in its middle.

## Settings

`[buildings]` in `naves.toml`, described in [the project file](project-file.md#buildings):

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | whether the map gets buildings. It changes nothing while the stage is off in the code |
| `density` | 0.155 | 0 to 0.4, the share of the built-up ground of a village or a town that its buildings may cover. It limits a village or a town only: a farm and a single building are always built, whatever the setting |
| `seed` | 0 | 0 to 9223372036854775807. The same seed and the same inputs give the same buildings. Another seed decides otherwise between models that suit a building equally well, and a building of another size may then stand in another place |

## The report

`build/report.json` gets a `buildings` section:

| Key | Meaning |
|---|---|
| `groups` | for `single`, `farm`, `village` and `town`: the `groups` of that kind, the buildings `read` in them, those `chosen`, those `placed`, and `dropped` by reason (every reason, also those with 0) |
| `read` | the buildings of OpenStreetMap on the map |
| `placed` | those that stand; a palace counts once |
| `dropped` | those that do not stand, for every reason |
| `skipped` | what is none of the buildings at all: `small` (under 12 m²), `kind` (a roof, a carport, a ruin without a castle tag), `broken` (no ring can be made of it), `outside` (its middle is off the map), `double` (twice in the data) |
| `user_only` | the buildings that stand because you placed them, without one in OpenStreetMap |
| `landmarks_dropped` | the landmarks that do not stand: `id`, `name` and `reason` |
| `dropped_buildings` | every building that does not stand, by id, with its kind and its reason: the list you copy an id from for a wish |
| `moved` | how far the buildings that stand were moved from their place: `over_1_m`, `median_m`, `p95_m`, `largest_m` |
| `gap_m` | the widest gap under a foundation, with the building |
| `step_m` | the highest step at a door, with the building |
| `models` | the models used, by path, with how often |
| `earth` | what shaping the ground moved: `pads` (buildings the ground was changed for), `near_limit` (those shaped up to within 0.5 m of their limit), `cut_m3`, `fill_m3`, `worst_m` (the largest change of a height) |
| `roads` | the metres the plan changed, by rule of the roads |
| `driveways` | `kept` and `kept_m`, `removed`, `cut` and `cut_m`, `at_wall` and `gone_at_wall`: what the plan and the walls of the buildings made of the driveways |

`read` is `placed` plus `dropped`, in total and for every kind of group.

## The game's files

The buildings are the game's own models. Náves reads their outline, height, foundation and entrances from the DayZ
Server install and keeps what it learned in `$XDG_CACHE_HOME/naves/catalog` (else `~/.cache/naves/catalog`); our tag
file `crates/naves-export/data/buildings.toml` names and classifies the models and holds no game data. The models the
world uses are copied into the build from the game install; an archive that is not there leaves its models out, and the
build names the archive once and builds those buildings of another model.

**Loot** comes from the mission the build copies: `mapgrouppos.xml` gets one entry per building that stands whose class
the server's `mapgroupproto.xml` knows, with its place and its turn. Without that file no building has loot, and the
build says so once. The loot itself is a later task, so no loot in the game is expected yet. The world requires the
addons of the models it uses, by their `CfgPatches`.
