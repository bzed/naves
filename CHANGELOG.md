<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- **The tree line of a mountain map without tree cover data comes from the drawn forest**: the highest wood of
  OpenStreetMap and the land cover, instead of a fixed height (2000 m real on a temperate map). The dwarf-pine belt then
  lies above the wood that is really there. `report.json` names the line and its source (`tree_line_m`,
  `tree_line_from`), and a mountain map without a tree cover file gets a warning that `naves treecover fetch` gets the
  measured density. Your own `[[vegetation.band]]` stay as they are.
- **Mountain pine grows where the map draws it** (alpine profile): drawn scrub from 500 m real below the tree line up is a
  closed thicket of mountain pine instead of ordinary scrub, and where a map draws such scrub there is no other belt above
  the trees. Without it the assumed belt keeps to grass. Thickets fill the gaps between the last trees, crests stay free,
  and single low pines stand in the hollows above the belt. No tree stands on rock or scree of OpenStreetMap from 300 m
  below the tree line up.
- **Forests grow on slopes of up to 60 degrees** instead of 45: at full density to 40 degrees, falling to a quarter at 60,
  or as dense as a tree cover file measures them. No big trees stand above 45 degrees. A `[[fill]]` of your own keeps its
  limits.
- **Cliffs are rock**: forest floor, grass, meadow and scrub turn to rock above a slope of 40 to 50 degrees (the limit
  wanders from place to place). The trees of a steep forest stand on that rock. `report.json` counts the cells
  (`cliff_cells`).
- **A paved footpath through a village or a town is pavement, not brown earth**: a `path`, `footway`, `cycleway` or any
  other painted line whose own `surface` tag says paved (`asphalt`, `paved`, `concrete`, paving stones, sett,
  cobblestone and their variants) is painted with the settlement's tarmac where it runs over a settlement or over
  ground that is tarmac already, and stays brown earth anywhere else. The build reports `roads.paved_path_m` and `roads.paved_path_earth_m` in
  `build/report.json`; where a terrain tile has no material slot left for tarmac the cells are drawn as soil, which
  `ground.merged` counts.
- **A place where people walk is paved ground**: a `highway=pedestrian` tagged `area=yes` or drawn as a
  multipolygon, and a `place=square` whose own `surface` says paved, are now lots, shaped exactly as a car park is: flattened, tarmac like a paved car park,
  roads inside them removed and access roads cut, with the same limits of size and slope. Their own `surface` tag still
  decides (a place tagged `surface=grass` stays grass), and a square of gravel or grass is no lot at all. Nothing of a
  car park is put on them: no parking bays, no parking tag. `roads.lots` in `build/report.json` counts them as
  `pedestrian_area` and `square`, and the build's lot line names them.
- **A `highway=pedestrian` line is built as a street**: a lane where only people walk, a marketplace or a shopping
  street gets road pieces like a `residential` street, with the same joins, findings and house fronts beside it, where
  it was a 1.6 m painted path before. Its `surface` tag decides the paving of the road and nothing else, and a hiking
  grade or a bad `trail_visibility` counts as it does for any road. A pedestrian way tagged `area=yes` is no line but
  paved ground, which the lot stage shapes like a car park (see below). **Every map's roads change with the next
  build** where its OpenStreetMap data has pedestrian lines; the build finds more road to lay, and `roads.km_by_family`
  counts it under `city`.
- **Generating a map with rivers and streams takes about a third of the time**: the Berchtesgaden example at
  `terrain_size` 2048 on four cores 124 s instead of 386 s, without water 53 s instead of 65 s. The step that makes room
  for roads, railways and water side by side now solves every part of the network that does not touch another by itself.
  Its answers are also closer to the rules, so **some roads, railways and streams lie a little differently with the next
  build**, at a few places by metres; look at your edits of road pieces there.
- **Streams come down far enough for a pipe under the roads and railways they cross**: up to 4 m instead of 2 m, with
  a sloped bed before the crossing instead of a fall at the road. Where that is not enough, because the stream ends in
  a lake or a river right behind the road, the road rises within its grade. Every crossing that still gets no pipe is
  told by the new finding `water_crossing_closed`, with the height that is missing and why, or with what else is in
  the way. The beds of streams change near every crossing with the next build.
- **Streams go on under roads and railways through rows of concrete pipes**, from the bed on one side to the bed on the
  other and with both mouths open, also where OpenStreetMap has no bridge. Before, most streams ended at a road and began
  again behind it. Two roads close together have open water between them where at least 6 m of the bed are open there. The pipes are
  numbered anew: an edit of a pipe (`edits/objects.toml`) may now belong to another one or to none (`orphaned_edit`), so
  look at yours after the next build. A map without water keeps its pipes as they were.
- **The main stream of a valley keeps its bridges**: a bridge of OpenStreetMap over the upper course of a river is no longer
  turned into a fill over pipes. The water comes down under a low deck before the road is raised. `river_closed` is now also
  told where such a stream has no water under its bridge.
- Roads lie nearer to their streets at tight bends and follow more of them: a row of pieces that stays near its line is
  preferred over one that swings wide to end at a slightly better heading, and line that a row leaves without a road
  counts against it. A road before a bridge turns towards the deck as early as before.
  **Every map's roads change with the next build.** Look at the hairpins of your map: at a few places a road now cuts a
  bend it went round before. Also look at your edits of road pieces (`edits/objects.toml`) after the build: an edit is
  matched to the piece of the same model within 25 m of the one it was made on, so it may now sit on another piece; a
  moved or replaced piece that finds none stays where it was as an object of its own (`orphaned_edit`), and a deletion
  that finds none is dropped, so the piece is there again. Edits of the road lines (`edits/ways.toml`) are not
  affected. Railways are laid as before. Some findings become more frequent (above all roads that are not drivable,
  `road_not_drivable`, and end caps that lie above the road they end on, `overlay_end_above`), also because a track that
  was laid straight across its hairpins now follows them up the slope. Generating a map takes longer.
- **`naves treecover fetch` goes on with the Hansen data when the Copernicus service fails**, instead of ending
  without a file: one warning says what failed, that the map has the Hansen data instead, and that
  `naves treecover fetch --source eu` fetches the Copernicus data once the service answers again. A Copernicus file
  from an earlier run stays on disk and in `sources.tree_cover`. `--source eu` still ends with the error, and when
  both sources fail the error names both.
- **A track keeps being a road whatever its hiking grade says**: `sac_scale=hiking` and `mountain_hiking` make a
  footpath of a `path` only, no longer of a `highway=track` or of a road above it — in the Alps mappers put the grade
  of a marked trail on the forestry road that belongs to it. On the Berchtesgaden example about 18 km of track that
  had no road at all appear, and the driveway bridges of such a track are built as roads, so `bridge_painted` tells
  them no more. `demanding_mountain_hiking` and harder, and a bad `trail_visibility`, keep their meaning.
- **The highest temperature of a map is 30 °C by default**, where a resting player in light clothes starts to
  overheat: the game's scripts build the heat comfort of the air alone as `(T - 24) / 40` and warn from 0.15 on,
  which is 30 °C. The hot months of a fetched table are not clamped onto the limit: up to 5 °C under it a month
  keeps its value, above that it comes down towards the limit, so a July of 38.4 °C becomes 29.7 °C and stays warmer
  than June. The night goes through the same rule and stays below its day, and a `max_temp_c` of your own counts the
  same way. A dry map has the limit also without a `[weather]` section, where Nasdara's July days had 38.4 °C; those
  days are cut off at 30 °C.
- **A build says whose temperatures a map without `[weather.real]` has**, with the command that fetches the real
  ones of its place: "The map has the temperatures of Nasdara; `naves weather fetch` fetches the real ones of its
  place". Until now nothing said so (#149).

### Added

- Buildings are in the code and switched off in this release (`BUILDINGS_ENABLED`): Náves can read the buildings of
  OpenStreetMap and group them into single houses, farms, villages and towns, but no map gets them yet. `naves.toml`
  has a table `[buildings]` (`enabled`, `density`, `seed`) for it, which changes nothing until then. Switched on, the
  single houses and the farms of a map stand: with the models of the game that fit them, placed up to 60 m from where
  OpenStreetMap has them, on ground that is shaped to take them, with farm roads turned to gravel and driveways ending at
  their walls. The build says in findings why a landmark is missing and how many ground pads were shaped up to their
  limit, and `build/report.json` has a section `buildings` with the numbers, the buildings that do not stand and the ids
  to ask for them back ([Buildings](docs/manual/src/buildings.md)). A building is edited in the editor like a pole:
  picked by its outline, moved, turned, replaced, deleted and reset, with a palace of several models picked, edited and
  outlined as one building. A model made for one thing (a petrol station, a police station, a mine) stands only for that,
  the cabins of a holiday camp only where a building is alone in the forest or the mountains, a hut for hikers is a cabin
  or a large wooden house, and a railway station gets the game's own. No building is more than a storey higher than
  OpenStreetMap says, or than the buildings around it, and on a slope a smaller house is taken.
  A dry map has the flat-roofed houses of Nasdara. The houses of a village and of each part of a town are of one family
  (wood, paint or red roofs, as OpenStreetMap says where it does), with some of brick and plaster among them.

- **The editor lists the buildings a build did not place**, on the Objects level under **Buildings not placed**,
  grouped by why they do not stand (*No room*, *Ground too steep*, *No model of this kind*, *Left out by the density*,
  *In villages and towns, not built yet*), with the name and the element of each and a **Bring back** button that asks
  the build for it — a wish in `edits/objects.toml`, one undo step, and **Undo** to take it out again. A click on a row
  shows the place of the building on the map ([Buildings](docs/manual/src/buildings.md)). It shows with the buildings of
  a generation, which are switched off in this release.

- **`[[wanted]]` in `edits/objects.toml`**: a building of OpenStreetMap that the plan dropped can be asked for again,
  by its id (`building/way/1234/0`). One wish per building; an edit of the same building (`[[object]]`) is what counts.
  The MCP tools take it as `object_edit {"object": "building/way/1234/0", "action": "wanted"}`, `objects_list` shows it
  in `wanted` and `object_delete` takes it back. A file without a wish reads and writes as before. **Nothing changes on
  a map yet:** buildings are switched off in this release, so a wish waits in the file until they are built.

- **Summit crosses, wayside crosses and shrines**: a `natural=peak` that OpenStreetMap gives a cross
  (`summit:cross=yes`) or that has a `man_made=cross` beside it gets the game's straight `Cemetery_SmallCross`, scaled to
  the size the map asks for — 2 to 3 m by the seed of the place, the `height` tag where it is one, and 4 to 4.5 m for the
  highest summits — and a `historic=wayside_cross` or `historic=wayside_shrine` one of the game's calvaries.
  ([Crosses](docs/manual/src/crosses.md)). A summit that says nothing gets one where crosses are common in the data of
  the map (at least five summits with one, and a tenth of the named ones) and it is named and prominent; there is no list
  of countries, the data decides. A cross stands at the highest place of the built terrain within 60 m of the mapped
  point and keeps 4 m off roads, rail beds, buildings, water and lots; a wayside cross that stands on a road steps 1.5 m
  beside it and faces it. Plants, forest objects and rocks keep 3 m off every cross, and two to four small stones of the
  rock stage lie at its foot. The models are looked up in the DayZ Server install: without one the crosses that need it
  are not built and the build says so once, and a model whose size changed is an error as it is for the rocks.
  `build/report.json` has a section `crosses` with the counts, and every cross is edited in the editor like any other
  object of the build (`cross/node/1234/0`), with its stones as its slots. `[crosses] build = false` in `naves.toml`
  turns the stage off and gives the build of before, byte for byte; a map without a cross tag builds the same with the
  stage on.

- **Switches for the water and the railways** in the project settings of the editor. Changing them there, or with `project_set` over
  MCP, generates the roads again at once; before, a change of `[water]` or `[rail]` showed only after Ctrl+R.

- **Every build now has the rivers, streams and lakes of OpenStreetMap**, with beds dug into the terrain, the game's own
  water in them, and bridges, culverts, pipes and fords where roads and railways cross ([Water](docs/manual/src/water.md)).
  - **What to expect:** roads, streams and rivers give way to each other by some metres. Small streams are as narrow and
    stony as on Chernarus, a creek that does not run all year is a dry bed. A river steeper than a rapid is dry, and at a few places
    the ground of roads still closes a river (`river_closed`). What does not fit is under **Problems** and
    in the report of the build.
  - Trees, bushes, forest objects and rocks keep out of the water and of dry beds; banks and shores are planted.
  - **It takes longer:** generating the Berchtesgaden example (`terrain_size` 2048, four cores) takes
    5 to 6 1/2 minutes instead of a little over one, and the whole build about 8. Nearly all of it is the step that finds room for
    roads, tracks and water beside each other.
  - **A map without water:** **Build rivers, streams and lakes** in the project settings of the editor, or `[water] build =
    false` in `naves.toml`.
  - The agent in the editor waits for the roads as long as they take, up to 30 minutes.

- **Rivers run on where the ground of roads closed them**: under a short bridge, between two roads or
  beside one the ground is dug open as far as no road gets a hole, and before a deck that is too short slabs carry the road.
  Where that does not do, the river runs into the ground through a pipe on either side, and the new finding `river_closed` tells the place.

- **Rivers without edges in their rapids**: the sheets of a river are fitted to
  each other where it falls and bends: tilted, moved a little or narrowed until no edge stands over the ground or the
  water below, and small steep sheets lead down where one still would. Where two sheets of different tilt pass
  through each other, the game still shows a thin line. The banks of a river rise evenly with the distance from its line, so
  that its shore is much less of a saw where it runs aslant to the terrain's grid.

- **No edge of the water stands in the air**: a river lies 0.6 m lower in its channel, so
  that the banks hide the straight edges of its pieces, its pieces lie beside its line where the channel does, and small
  extra ones close the outside of its bends. Where a river, stream or creek starts or stops, its bed runs out and its last
  piece is tilted into the ground, or left out. Small streams have no plain sheets of water but at fords, and the shore of a lake is closed where a stream meets it.
  The last piece of a stream no longer lies on the shore or reaches out over the lake.

- **The new finding `bridge_painted`** (information, build only) tells the bridges for cars that are only painted on the
  ground: driveways and parking aisles that join no two roads, and tracks tagged as hiking trails.

- **Streams lie in the ground**: a stream or creek with a bed under 8 m is a narrow V cut into
  the ground, with no banks built up, and carries the stony streambed pieces of the game as on Chernarus, in sand, moss or
  leaves like the land around, in bends the short, narrow piece of them. The pieces lie in the plane of their ground, sideways too, so that a stream keeps its water down slopes
  of up to 66°. Rivers and wide streams stand no higher than the ground on their lower side, or where a lake backs them up. The new finding
  `water_corner` tells the corners of water pieces that are left over the ground.

- **Streams run into the fill of a road through a pipe**: where the fill at a
  culvert is high and steep enough, a concrete pipe sticks out of it on both sides with the stream in it. No pipe is
  laid where no water is seen before the fill.

- **Water makes room beside the roads and tracks as they are built**: a river
  or stream with no room for its bed moves up to 10 m to the side once the pieces are laid, without its level rising, and
  an abandoned railway gives way to a river (`trackbed_gives_way`). Fewer rivers are cut into pools. A river drawn as an
  area stays and is told (`road_water_conflict`), and so does the water at the pipes of a bridge built as a culvert.

- **No road is raised beside a dry creek or ditch**: only a river or a stream
  holds the road beside it above its bank.

- **Streams and rivers without steps**: the water follows its bed without a
  ladder of strips, a wide stream up to 35° and a river up to 30°, mostly under 15°. A river's steeper bed is a dry gully with boulders, and the water
  ends under the bed there. A stream that simply stops runs out smoothly. No water is laid over the carriageway of a
  road that is no ford and no bridge, nor over a track or lot. Stones are tilted with their ground, keep off roads, and
  flat slabs no longer lie on slopes, rock or snow. The new finding `water_step` tells steps over 0.3 m that are left.

- **The road at the end of a bridge has ground under it**: where the bed took
  the ground from under the road beside the deck, it is raised to the road again. `bridge_end_hole` tells what stays open.

- **No ferns in the water**: the ground under rivers, streams and lakes is
  the stony one, the only one without plants. It takes one of the four materials of a terrain tile
  before the ground the map data gives.

- **Fewer edges and islands in the water**: a streambed leans to the side until
  its corners lie in the ground, thin ridges between two waters of a river are dug under the water, but not ground
  you shaped by hand, and a pond whose shore was opened by more than 50 cm stays dry (`lake_left_out`); a stream that
  meets it ends in the ground before it.

- **A stream is seen to run into its lake**: its water is led over the sill at
  the shore instead of ending under the ground some metres before it.

- **Lakes have a natural shore**: the shore is the line where the ground meets
  the water, no longer the edge of a square plane, and no corner of one stands more than 5 cm out of the ground. A lake
  comes down by up to 1 m for it, and ground beside it is raised by at most 30 cm. A small lake, or one on a slope, that
  gets no such shore gets neither water nor bed (`lake_left_out`).

- **No water above a road beside it**: where a river or stream would stand
  more than 0.5 m above a road right beside it or past its end with no room for a bank, it is left out there; `water_above_road` tells it.
  A stream that would end more than 1 m over the ground there or at a culvert is left out for up to 20 m more.

- **More of the water on roads is told**: `road_in_water` counts the outer edge
  of a road from 0.3 m of water on, and tells a ford whose water came down for another road.

- **Lakes stand at the low side of their shore**: the level is the height a
  tenth of the outline lies under, no longer the median of it, so that a pond on a slope hangs over less dry ground.

- **Water comes down under the roads**: the levels are solved a second time
  once the roads, tracks and lots are built, and keep 10 cm under those that lie lower, a river or stream by at most 2 m
  and a lake by at most 1 m. A lake that would have to go deeper keeps its level and has no water around the road.

- **Roads keep their own ground beside water**: no bed, bank or lake is dug or
  held under a road, a track or a lot and one terrain cell on either side, so that a road beside a stream is no longer
  tilted into it. A ford and the ground under a bridge stay the water's. `rail_in_water` tells the water that lies on a
  track as `road_in_water` does on a road.

- **Water measured on the road**: `road_in_water` tells the water that is laid
  on a road or lot, against the finished ground between its edges and more than 5 cm deep, once for each stretch with its
  length and depth, lakes included. It replaces the findings that compared the road's planned height with the bed or the
  bank. The build report has the rivers and streams that show no water (`hidden_km`, `hidden`).

- Small streets are in the code and switched off in this release (`SMALL_STREETS_ENABLED`): with it, `residential`,
  `living_street` and `service` roads are built 7 m wide instead of 10 m, so that houses fit beside them. They are laid
  with the 7 m road of Chernarus and Livonia (`asf3`) and its junction pieces, like the tertiary roads. Grey roads inside
  villages and towns (`asf3sakhal`) are in the code as an option that is off; which of the two stays is decided later.
  A road with `naves:keep=yes` keeps its width. Such a street still has no barriers at a level crossing and paves the
  car parks it paved before; beside a tertiary or unclassified road it gives way (at junctions, and where the two run
  side by side only the tertiary road stays, and in heights the tertiary road comes first). Switched off, the rule
  changes nothing in a map.
- The editor's list of models and the MCP tool `catalog_search` show the grey pieces of the 7 m road with their names and
  sizes, in the group *Pieces, narrow asphalt, grey*.
- Two plant models of our own for the dwarf-pine belt, in `models/pinus_mugo/`: a flat, creeping *Pinus mugo* of 1.0 x 3.0 m
  and a full-grown one of 2.5 x 3.5 m, with textures and scripts, all CC0. They are part of the program, which grows
  by about 11.5 MB.
- Worlds can hold plant models of Náves (`naves\plants\...`), planted by the belt, named by a `[[fill]]` or placed by an
  edit. A world with one of them gets a second archive, `addons/naves_plants.pbo`, signed with the key of the project,
  and requires its addon `Naves_Plants`. The archive is part of the mod of the world, so players and servers need
  nothing more than that mod. A world without these plants has no second archive. A world named `plants` cannot use them.
- The alpine dwarf-pine belt is planted with Náves' own *Pinus mugo* instead of spruce bushes and small Scots pines:
  full-grown plants at its foot, flat ones at its top and a mix between them, with crowns that cover the ground of a
  thicket 1.1 times and that of a patch 0.5 to 1.0 times. The flat plant follows the slope up to 35 degrees, the
  full-grown one half of it up to 15 degrees. Cold and dry maps, the other profiles, `[[vegetation.band]]` entries of
  your own and a `dwarf_pine` fill with `models` keep their plants.
- The model browser lists Náves' own plant models in the group *Plants: Náves plants*: they can take the place of a tree or
  bush, or be placed, and `catalog_search` finds them. The map draws their outline and the 3D view their box, in the
  colour of plants.
- The vegetation tag file knows the mark `belt`, for plants that only the dwarf-pine belt chooses automatically, and
  lists Náves' own two *Pinus mugo* with it. A `[[fill]]` or a tree edit that names a marked model uses it anywhere.
- Every build now plants the vegetation (forests, scrub, hedges and trees), the forest objects and the rocks. Power lines
  stay off.
  - **It takes longer:** builds, and every time the editor builds the roads again (also by itself, after a terrain edit).
    On the Berchtesgaden example, generating the map takes about 92 s instead of 50 s.
  - **A map without plants:** set the densities in `[vegetation]`, `[forest_objects]` and `[rocks]` to 0. The hunting
    stands and feeding places that OpenStreetMap maps are still built, and the ground keeps the forest floor and the
    rock or grass on earthwork.
  - **It needs** `addons/plants.pbo` of the DayZ Server install (with `[vegetation] density = 0` only for trees you moved
    or replaced with a plant of the game) and every file listed in `sources.tree_cover` (not with all densities at 0). Without one a build stops
    and names it. The editor and the MCP server make the map without plants, forest objects and rocks and warn; the edits
    of these wait in their file.
- The editor shows the warnings about its map, such as why the plants are left out, in the log and under **Problems**. The
  MCP tools `roads_stats` and `validation_list` have them as `warnings`. While it plants, the editor says so.
- `naves.toml` has a table `[forest_objects]`: how many hunting stands, feeding shacks, feeding racks, beetle traps,
  anthills and rows of wood piles the map gets per km² of forest (0 to 50). They need the vegetation.
- `naves.toml` has a table `[rocks]`: `density` (0 to 4, default 1) and `colour` (`"grey"` or `"bright"`, as limestone).
  Bright maps get two of the game's wall rocks as big rocks and
  grey bare stones. A rock does not lie where its underside would show over a ledge.
- The build places rocks: big rocks before the trees, which keep 1 m from them, and
  stones between the trunks, with edits in the editor (shown with the trees), `object_edit` over MCP, a `rocks`
  section in `build/report.json`, their addons and a check of the installed models. The Berchtesgaden example asks for
  bright rocks.
- The build places the forest objects: hunting stands and feeding places of
  OpenStreetMap and random ones, beetle traps, anthills and rows of 2 to 5 wood piles (mostly 3), with the trees kept
  off them (dead and untagged models of a `[[fill]]` of trees too), edits in the editor, a `forest_objects` section in
  `build/report.json`, their addons, a check of the installed models and loot entries for stands and shacks.
- The 3D view shows the objects of the map as boxes: road pieces, junctions, bridges, rails, trees and the models you
  placed (not the wires of power lines), each with the size of its model and standing, turned, leaned and scaled as in
  the built map; a building or a prop shows that box until its model is there. The colour tells buildings, plants,
  props, bridges and roads apart; a model that neither the game nor the chosen mods have is a grey cube with an orange
  mark over it, and the box of a bridge ends at its deck. The boxes come and go with the layers *Objects* and *Trees*,
  and the one under the pointer and the selected ones are highlighted. They stay while the roads are built again with
  **Ctrl+R**.
- The 3D view shows buildings and props, also those of mods, with their shape and textures instead of a plain box. A
  model without a single solid pixel in its pictures, such as the surface of a river, a lake or a pond, keeps its box.
- The *Models* button under the rose of the 3D view switches them back to plain boxes and on again, and the choice is
  kept in `settings.toml` (`[map] plain_boxes`). While it is off, the view reads no model at all.
- The 3D view shows the forest objects (with the layer *Objects*) and the rocks (with the layer *Trees*) as boxes too.
  They can be selected, moved, turned and taken away there, and models can be placed on them.
- Models can be placed in the 3D view: the picked model hangs at the pointer as a see-through box, turned with
  **Alt+wheel**, and a click puts it exactly there, on the ground or on top of a building, bridge, panel or prop, with
  the height above the ground that this takes. A road piece or junction goes on the ground below such a top, where the
  game lays it.
- Objects can be moved, turned and scaled in the 3D view: with **Move**, **Rotate** or **Scale** the selected object
  has arrows, rings or a handle to drag, along the axes of the world or, after **Shift+X**, its own. A placed model
  can also be raised, and pitched and rolled unless it is a house, which always stands upright; an object of the build
  can be moved and turned around the vertical. The box follows the drag, one drag is one undo step.
- **Shift+G** lays the selected model along the ground under it, on the map and in the 3D view, and the properties of a
  model have **Pitch** and **Roll**.
- A placed model can be pitched and rolled: `pitch_deg` and `roll_deg` in `edits/objects.toml` and in the MCP tools
  `model_place` and `model_change`. Houses and other buildings, road pieces, junctions, bridges and panels stay
  upright. Older versions of Náves do not read a file that has these fields.
- Buildings placed by hand are listed for loot: every object of the map whose class the server mission knows
  (`mapgroupproto.xml` of `dayzOffline.enoch`) gets its entry in the built mission's `mapgrouppos.xml`. Loot itself
  also needs economy files made for the map, which Náves does not write yet.
- The model browser of the editor lists every model of the game, not only the road pieces: the Objects level and
  *Everything* show houses, plants, props and the rest, read from the DayZ game install, with chips for the
  categories (Roads, Buildings, Plants, Props, Military, Water, Rail), rows with in-game name, class and size, and a
  search over class names, in-game names, folders and descriptions. Any of them can be placed on the map.
- A project chooses the mods its models may come from (`[[mods]]` in `naves.toml`, the section *Mods* of the project
  settings): Workshop mods found on the computer, or folders below a mods folder set in the settings. The model
  browser gets a chip for each mod, a missing or unusable mod or model is listed under Problems, and the settings have a *Models*
  tab with the mods folder and the language of the in-game names. **Check again**
  reads the mods anew, for example after Steam updated one. *Shape the ground to fit* cannot be switched on for a model
  that the build cannot shape the ground to.
- `naves build` takes the placed models of the chosen mods and declares what the map needs: the `CfgPatches` of the
  archives of the placed models are added to `requiredAddons`, `build/mods.json` and the build output list the mods
  players need, a chosen mod that nothing comes from is a note, and a model that may be a missing mod's stops the build
  with the mod's name and Workshop page; in a project with mods a model that nobody has stops it at the start.
  `earthwork = "fit"` on a model without an outline in the road catalogue is a warning.
- The MCP tool `catalog_search` searches every model of the game and of the project's mods, as the editor's model
  list does, and answers with name, category, classes, description, mod and size, and with the number of all matches. The
  footprint of a result is given relative to the point the model is placed at.
- The in-game road check (`tools/ingame-check`) loads the mods of a build's `build/mods.json` into the test server and
  the client, before the map, with their keys.
- **Streams move off spurs**: where OpenStreetMap draws a waterway over a rise of more than 5 m,
  the line is moved up to 20 m into lower ground where that means a shallower trench, without changing its ends, its
  confluences, its fords or its crossings with roads and railways, and keeping the corridor step's room beside those it
  does not cross. The build report counts them (`water.spur_moves`).

- **Roads and water share one bank**: a road beside a river or stream is held at
  or above the top of its bank and no higher above it than the slope between them takes, as far as its own limits allow
  (joint height solve only). `road_in_water` says so where it still stands in the water with no bank holding the water
  off, and `corridor_exception` where it stays more than 2 m above its slope, once for each road stretch. A track is
  never moved for water: it is reported (`rail_in_water`, `corridor_exception`). A moved stream whose channel is cut more
  than 6 m where it was moved is a `corridor_earthwork_large`. A ford with no joint near now holds its road at its own
  place.

- **Bridges, culverts, dips and the surroundings follow moved water**: what reads a stream,
  river or canal after the corridor step reads it where it was built, power lines and vegetation keep off the moved
  channel at the width of its banks.
- **Streams and roads share the room**: the corridor step may move a stream,
  creek or river sideways (10 m, a river 6 m) as it moves roads and railways, also with the rail stage off; lakes, rivers
  drawn as areas and water held by a weir, waterfall, ford, culvert or crossing stay. Runs it cannot explain are the new
  findings `road_water_conflict` and `rail_water_conflict`, held ones are a `corridor_exception` with the new causes.
  Two waters ask each other for no room, but no move brings them into each other. A road that had to be kept from a
  detour or out of water in one place is bounded near that place only; its other places still move. Beside water the room a slope takes follows the move, so a
  line that moves up a slope gets the room it needs where it ends up. A `corridor_exception` names its cause at every
  run and over the part it covers, with new causes: a knot, a detour, another water, the map's edge and a line that
  would cross itself. A limit of a move is named only for a line that moved away from the other one, and a hold also
  beside its place, as far as the line's tightest bend keeps it from leaving it.
  The two ends of a road of at most 30 m between two junctions move at most 15 % of its length against each other, so
  that it stays drivable and its junctions keep their angles.
  A short connector across a river area takes the river's width, no longer its length along the river, and a water
  area that holds or wraps a road is named as its cause.

- **Measures of the water**: `water` in `build/report.json` and `Water
  measures:` lines in the log hold the kilometres of rivers, streams and creeks with water, bed and culvert, the lakes,
  the earth the beds move, the ten deepest cuttings and the crossings by kind. The manual has a page on water.

- **No cutting behind a source**: where the water starts or stops, the banks
  are no longer cut into the ground behind the end.

- **Roads and railways meet the water**: where one crosses a river, a stream
  or a creek, the crossing is taken as an OpenStreetMap bridge, a ford (`ford` on the road or on a node of both ways),
  or a culvert. A stream or creek without a bridge, a `tunnel=culvert` run of the water and a bridge that is built as a
  fill take the bed and the water pieces out under the line, so that the road stays on its own ground; a ford raises the
  bed to 0.5 m of water with ramps of 1:3 and ties the road to it, which shapes the ford's bed under itself; where the
  water over the road is more than 0.75 m deep it is reported as `road_in_water`. Where the water at the end of a culvert
  stands more than 0.3 m over the ground, `water_leak` says where it ends in the air. 
  A road or a railway over a river without a bridge gets one: a road is cut from bank to bank (not along a road that
  runs beside the water, and as one bridge with a bridge over a dip or a railway it meets) and gets its part as an
  OpenStreetMap bridge does, a railway a chain of rail bridge models; where none can be built, or what was built does not
  reach over the bed, it crosses on a causeway, reported as `road_over_water` or `rail_bridge_not_built` with the reason.
  An added road bridge takes no model that would hang into the ground under it or run past its cut into the air. A road
  is raised in both height solves until a bridge's deck is 0.5 m over the water, a track never is, and a deck under 2 m
  is the new finding `water_clearance`.

- **The water of a map is the game's own pieces**: every reach of a river or a stream is laid with a chain of the
  straight water pieces of the install (`river_24_*`, `stream_14_*`), scaled uniformly as the vanilla map scales them
  and pitched to the water surface up to 8° for a river and 35° for a stream, the game's own limits. The chain is the
  cheapest way along the reach: a piece is as long as the profile, the line and the trough let it be, ends where the
  profile or the line bends, overlaps its neighbour by what the turn takes out of it (0.2 m at least), and stands within
  0.20 m under and 0.10 m over the profile except where the profile is steeper than the pitch limit, where the water
  falls at a joint and never rises downstream. A 24 m river with one bend of a right angle takes 5 pieces, a winding
  kilometre of stream about 110. Each piece is as wide as the trough its own stretch needs, measured on the ground the
  carve left, plus 0.3 m each side hidden in the bank; a side of the trough that does not close within the channel's
  crest and one more terrain cell is open and gives no width (on a river, where the other side closes, it counts as the
  channel's crest if the ground there is at most 0.5 m under the water). A river wider than a piece is laid with up to 4 rows
  side by side that overlap by 2 m at least. The origin of a piece stands below the water it shows by the amount the
  game shows (`river_24` 0.17 m, `stream_14` 0.09 m, a lake plane 0.10 m). Lakes are covered with `lake_50x50` planes
  turned to the narrowest rectangle around the outline, only where they meet the map and touch the water, and the ground
  inside a plane but outside the outline is raised 0.1 m over the water by the carve, where that takes 1 m or less. Creeks
  stay dry, with stone groups along the bed seeded from the project's seed, and water only on stretches whose bed runs
  under 2 % for more than 20 m. Two findings are added. `river_wider_than_pieces` names a river that even 4 rows cannot
  cover over 20 m or more of its length; `water_leak` names a lake (one finding with the area and the worst place) or a
  reach whose visible piece edges, as laid, stand more than 1 m over dry ground for 10 m or more (a lake: 0.3 m and 16 m2). The profile the pieces follow is limited by the ground the build
  finished: where a deeper channel beside a reach dug its bed away, the surface is taken down to the bed that is there plus
  the channel's own water depth, with a pit holding its water up to its sill downstream (a bed that is intact again past a
  dug-away stretch carries its own water), never rises downstream, and ends where the reach it flows into begins (not under a
  lake's backwater); creeks are taken down with their ground the same way; the level solve, the carve and the ties of roads and rails are not changed. No piece or stone
  group is laid off the map, and a reach longer than 4 km between two ends of its water gets a warning instead of silent
  gaps.

- **A `lake_too_shallow` finding stands on the map**: its place was the first point of the lake's outline, which can lie
  beyond the map's edge (2 of 68 on a real map). It is now the first point of the outline the map holds, or where an edge
  of the outline enters the map; a lake wholly off the map gets no finding at all, since there is nowhere to walk to.

- **A lake's shore runs 1:5 for its first 5 m and then 1:2 down to the bed**: the shore used to run at 1:5 all the way
  down, so the bed of a lake 3 m deep lay 15 m inside its outline and a pond 14 m across never reached the depth a player
  swims in. The first 5 m from the outline now drop 1 m at 1:5, and the rest of the way to the bed is at 1:2, so a 3 m bed
  is reached 9 m inside and only lakes with no place that far in are reported by `lake_too_shallow`. Both parts are named
  constants (`SHORE_RUN`, `SHORE_SHALLOW_M`, `SHORE_RUN_DEEP`).

- **A bed narrower than two cells takes every vertex of the cells its centre line crosses**: a stream or creek drawn
  between two rows of terrain vertices, or on a diagonal, used to be dug into the vertices on one side of its line only,
  so the ground under the water could stand a whole channel depth above the bed (68 % of the stream samples of a real map
  were above the bed, 7 % by more than 25 cm). The V of a narrow channel is now as wide as the cells the line crosses on
  both sides.

- **A reach on a cross slope comes down instead of a bank going up beside it, and a built bank is low**: the level solve
  now samples the ground at the lower of a reach's two bank tops as well as at its centre line, so the banks of a channel
  on a hillside hold the water down rather than being filled up. What is left to build is capped at
  `BANK_BUILD_MAX_M` (1.0 m) above the vertex's own ground, and a bank that is built falls away outside the channel at its
  class's slope to the ground instead of standing as a wall one cell wide.

- **`road_in_water` and `rail_in_water` report a line whose height parts from a bed the water dug**: the beds the water
  stage carves are held ground, as hand-shaped ground is, but a place where one of them keeps its height is the water's
  finding and not "ground you shaped by hand". Where hand-shaped ground and a bed hold the same vertex, the hand's stays
  and the finding is yours.
- **A road is tied to the water where it crosses a reach, and where it runs inside one's channel**: the height solve holds
  a road to the bank top at each point where the road's line crosses a reach's centre line, and at samples taken while the
  road lies inside the channel of a reach up to the top of its banks (half the top width, not half the bed). A tie holds at
  its own place on the road, and a tie that lands on no joint of the road profile is reported with `road_in_water` when the
  road ends up under the bank top there instead of being dropped in silence. Bridges and tunnels are not tied.
- **`carve` takes the spans of a reach it leaves undug** (water plan Task 7): `beds::carve` takes the parts of a reach a
  crossing takes, by reach id and in metres along it, and digs no bed, bank or cut there. The build gives none yet, so
  every reach is dug over its whole length.
- **New project setting `[water] lake_depth_m` (default 3.0, 1.5 to 30)**: how far a lake's bed lies below its level, in
  metres. The bed is dug inside the lake's outline and its shore runs down to it at 1:5 for its first 5 m — which drop
  1 m — and then at 1:2, so a 3 m bed is reached 9 m inside the outline and the bed is flat where the lake is wider than
  that; the shallowest value is the depth a player swims in (~1.5 m).
- **New finding `lake_too_shallow` (warning, build only)**: a lake with no place deep enough for a player to swim, because
  its outline is too small for the two runs of its shore to reach the depth the project asks for. It names the lake, the
  depth its water reaches and the depth of its bed.
- **New finding `rail_stretch_lost` (warning, build only)**: a railway stretch that carried track in the build's first fit
  and of which nothing is laid when the track is fitted again after bridge spans were cut into the lines is reported with
  the stretch (or the part of it, such as the one after a new bridge) and its length; the `rail_gap` alone did not say that
  the track had been there.
- **New findings `bridge_deck_far_from_ground` and `bridge_clearance_implausible` (warnings, build only)**: an end of a
  bridge's deck higher above the original ground than the bridge can stand there (the road's earthwork allowance, for a
  panel grid what hangs below it plus 3 m and the clearance over a road or railway under it), and a clearance under a bridge more than 30 m over what it should be, are
  reported with the bridge, the place, the height and the limit. Neither changes the build: they catch a height the solve
  was given from something that is not there, which was built silently before.
- **A `corridor_exception` says how much track stands on the road of the run**: a run of pieces of track on a road that the
  corridor step explains with a cause (a crossing, a bridge, a kept way) is no `rail_piece_on_road` of its own, and used to
  vanish from every output; the message of its exception now names the pieces and the metres of track on the road.
  Only a run that a `corridor_exception` finding actually carries is left out; any other run stays a `rail_piece_on_road`.
- **A minor road that lies in a railway's bed is cut out, and every run that is still short says why** (the corridor
  step's findings, spec 5.5): a track of mud or gravel, a `highway=service` road or one no vehicle has to drive (never one
  whose surface OpenStreetMap tags as asphalt) that still lies with its surface in the bed of a railway or in a channel
  over 30 m or more is cut out of the graph instead of being reported — each of the two parts ends as a dead end whose
  end cap keeps the room of its bed (6 m from a track's centre line, a channel's bank berm) — unless that cut would split
  the road network or the line is held there (a bridge, a lot, `naves:keep=yes`); a cut that splits is kept, and the cuts
  elsewhere are made. A run that still lacks its room and whose cause the step knows is a `corridor_exception` naming both
  lines, the place, the length, the shortfall, the cause in words, the id of what holds it and what to do about it (clear
  `naves:keep=yes` in the editor or in the project's `edits/ways.toml`, or move the road); a run it cannot explain stays a
  `road_rail_conflict`, which is a defect. `corridor_road_dropped` tells what was cut out and `corridor_earthwork_large`
  a moved road whose cut or fill is over 6 m. `Stretch` and `FeatureKind::Road` carry the new `service` flag (tagged
  `highway=service`), which does not cut a stretch: a residential road that goes on as a service road stays one.
- **Roads give way to a railway beside them** (the corridor step, `CORRIDOR_ENABLED`): where OpenStreetMap draws a road
  within the 6 m a track keeps to a road's edge, the road is moved sideways until the room is there — at most 20 m sideways, with
  the road's fit, the junction pieces, the overlay ends and the junction angles worked out again on the moved lines — and
  the track stays the line the fit chose. Held (nothing of them moves): a bridge and a tunnel with the 25 m leading up to
  them (on into the next stretch where that arm is shorter), the 10 m each side of a place where two of the lines cross
  (holding each by the other's id), a roundabout, a road inside a lot, a `naves:keep=yes` way and an end at the map's
  edge; a junction moves with its through road, and a road end drawn under another road goes with it, the shift tapering out
  along that road and stopping short of any part of it that is held. A build in which two
  members run side by side adds a `corridor` section to `build/report.json` (`before`, `after` measured again on the lines
  the step made, `moved`, `dropped`) and a warning once for each moved stretch that has object edits; a build in which
  nothing runs side by side is byte for byte what it was. With the water turned off water moves, holds and
  cuts no road and no track: how close they run to the rivers and streams of OpenStreetMap is only measured, and a map with no track (no
  railway, or abandoned trackbeds only) is built as without the step. A run that stays short
  because a lake or a river area keeps a road out of it is a `corridor_exception` naming the water.
- **A road beside a railway is brought to the track's height where the slope between them has no room** (the corridor
  step's bank ties, `naves_core::corridor::bank_ties`): for every pair of a railway and a road that run side by side, one
  row every 8 m in the joint and in the grid height solve holds the road's height to the track's within what the rail's cut
  and fill slopes between their edges take. A railway's height is never pulled toward a road: the track is solved first,
  without the road, and every tie (and every level crossing) holds the road to that fixed height, so only the road
  moves; in the grid solve the terrain under the track's bed is held at the height the track was solved to as well. A tie
  end snaps to a joint within 4 m, else the tie is dropped, in both solves; two roads and a road beside a waterway have
  no tie (no slope is known between them). What a tie cannot hold is a `road_rail_conflict` that says the road cannot
  come to the track's height. The ground between two members is one slope from one edge to the other for any pair of
  members, not only for a bed and a road beside it.
- **A railway moves as a whole where the roads cannot make the room** (the corridor step's second pass): the track is
  fitted plainly first, so the rail members are the lines the track is built from, and each run is measured on those; after
  the roads have given way, a group of lines that still lacks more than 20 m² of room has its railway solved again with the
  track free as one line (every rail stretch joined through plain two-way rail nodes to a stretch that has a neighbour moves
  with it over its whole length; a switch or any node with three or more rail arms ends the chain and stays fixed), the track fitted again on the moved line (through the build's fit memo), and the move kept only
  where that fit leaves no stretch out and breaks no join (no new kink or gap between pieces; an end that misses its line
  by a few centimetres can still add a `rail_gap` closure miss) and the group lacks less in all; else it is tried
  once with the retry parameters, else the plain fit stands. What a group still lacks is reported with the id of the line it
  is short of and, where it can be named, why the room could not be made (a hold, a bridge, a crossing or the map's edge).
  A group is a whole connected network, so the second pass judges each chain of railway on its own: a chain whose move
  breaks the track is held and the rest is solved again (up to 3 times), and a solve the solver gives up on (the iteration
  limit) is tried again with the retry parameters instead of ending the pass. The second pass does not free the whole
  network: it solves the neighbourhood of each railway chain (the chain, the roads and waters next to it and those that
  share a node with them), chains whose neighbourhoods meet together, and holds the rest of the network where the first
  pass left it, so a program has some thousands of unknowns, not tens of thousands. `road-analysis` prints what the pass
  did for every group and sub-group (`BUILD CORRIDOR pass2 ...`, with the members and unknowns of each); `report.json` is
  unchanged.
  A move that would make or remove a crossing no longer gives a whole group back: both members of each changed crossing
  are held around it (10 m either side of the place, or the whole member where a node lies within 10 m of it or a first
  window did not mend the crossing) and the group (or the part of the second pass) is solved again, up to six times, and
  only a crossing that still changes then gives the group back. What the first pass held stays held in the second, and
  the holds are recorded as moves not used (cause `Crossing`). A road end within half a metre of another line counts as a
  contact, one crossing, for as long as it stays within half a metre of it, so rounding no longer flips the count. `road-analysis` lists
  every changed crossing and what was done about it (`BUILD CORRIDOR CROSSING ...`).
  The old rail-from-road push is gone: a track is no longer moved away from a road before it is fitted, the corridor step
  owns the room between a road and a track. `clearance_moved_m` is gone from the `rail` section of `build/report.json`
  (it only told what that push moved; the railways the corridor step moves are in its `moved` list); `clearance_before`
  and `clearance_after` stay, `clearance_before` measured on the lines of OpenStreetMap.
- A project setting turns railways off: `[rail] build = false` (default `true`) builds the map as with the rail stage
  off, with no track, trackbed, platform, level crossing or rail bridge and no road moved for a railway; the build says so
  when the map has railways.
- **Railways are built**: the `railway` ways of the OpenStreetMap copy are laid with the game's own track pieces (the standard set, or the small set for a narrow-gauge line), with turnouts, railway bridges, level crossings with their blocks and barriers, signals, buffer stops and platforms beside the track, an abandoned line gets its profile, bed and gravel path but no track, and the terrain is shaped to a bed levelled to the rail's profile with the track held at or below `[rail] max_grade`, solved together with the roads. The stage is on by default (`naves_core::rail::RAIL_ENABLED = true`, the maintainer's decision of 2026-12-13, spec 5.9); `[rail] build = false` in the project file turns them off.
- Fits are kept between builds: a road or rail segment that a build fitted is remembered in `$XDG_CACHE_HOME/naves/fit` (else `~/.cache/naves/fit`, `$XDG_CACHE_HOME` respected), so a build that follows one with the same input makes no fit at all and one whose input changed only partly makes only the fits that read the change; the folder is trimmed to 2 GiB, oldest first, and deleting it is always safe. `naves build --no-cache` (and `NAVES_CACHE=off`) makes every fit again; the output is byte-for-byte the same either way. The cache removes only its own files and follows no symbolic link, a build without a cache folder of its own (neither `XDG_CACHE_HOME` nor `HOME` set) keeps no fits, and a fit file larger than 16 MiB is a miss.
- `naves build --threads <N>` (and `NAVES_THREADS`, default half the available cores, at least 1): runs road and rail piece fitting and the parallel build stages across several cores under the configured thread cap without changing build output.
- `naves build --timings`: prints a `TIME` table of where the build spent its time (`TIME <name> calls <n> total <s> max <s>`, sorted by total time) to standard error, without changing `build/`.
- Platforms keep their room: a platform piece with no room beside its track (a road or another track's bed) has its track pulled aside by up to 8 m before the track is laid, and one that still has no room is not placed and reported as a `road_rail_conflict` finding with the shortfall in metres. A railway's own room to a road is the corridor step's (below).
- Railways in the game (12d): pieces of track are pitched to the grade of the profile (no stairs at the joints); the track and what stands on it sink into the bed (0.5 m, the small set 0.08 m), and the bed is 5 m wide (9.5 m for double track) instead of 6 m (10.5 m); a level crossing is drivable: the crossing block stands like the track and the road is held at its top (0.56 m above the rail's profile, 0.19 m for the small set), the ground under it follows; an abandoned line gets no crossing block or barriers.
- A level crossing no longer bends the track in the grid height solve: a piece of track is rigid, its height and pitch come from the profile at its own two ends (the mean of the two at its middle), and the road, not the track, gets the hump of the crossing block (0.56 m, the small set 0.19 m, over the width of the bed across it, with ramps at the road's own grade limit), as in the joint solve; the ground around the crossing is shaped to it again after the solve. The bed under a crossing block ramps down at its fill slope just beyond the road, not to the next joint of the track.
- The room a railway keeps from a road is measured on the line of OpenStreetMap: the slope between the track and a road counts only where the road's edge is within 15 m (and the room is never more than 15 m), so a road up a hillside no longer asks for 40 m; double track counts with its own bed; a road that ends within 5 m of a line is a crossing there. `build/report.json` measures what is still short on the lines as laid, and each run has `summed_m2`. (The corridor step now makes this room, see above; the move of a track away from a road that this entry first described is gone.)
- The ground between a railway's bed and a road beside it is one even slope from the edge of the bed to the road's edge, in both height solves (no step or wall between them steeper than the cut at 1:1.5 or the fill at 1:2), and the room the railway needs from a road on a hillside is measured from the height of the road's centre line.
- A railway line that the corridor step moves as a whole is judged on its fit: a stretch that has a gap, a kink or is left out only with the move loses it (see the second pass above). The signals, stations and buffer stops of a moved line are found up to 16 m from it (was 6 m, less than a move from a road and a widened curve), and one further away is the new finding `rail_point_lost` instead of being left out silently. In the grid height solve a level crossing whose road and rail the solve left apart gets no hump of the road and no raised ground any more (the step is told and no block is laid, as before). A level crossing inside a junction piece holds the road's surface at the rail heads in both height solves (no block lies there; the ground under it is raised to them), and its step is measured against that. A track that starts a few centimetres from the end of a bridge (a join that could not be made pose to pose) starts at the bridge's height in the grid height solve too. A road that crosses a railway (or ends at it) and then runs along it counts as crossing only as far as the crossing angle needs to give the room (at most about 50 m, was 150 m), so the clearance beside it is measured and the line moved there.
- A platform between its track and a loop or a branch that leaves the track at a switch near it is no longer made on that track: a track that shares a node with the platform's own track has to stay as far from the platform as the own track (the track's continuation does), else the platform is told as a `road_rail_conflict` and left out.
- Another track too close to a platform (a loop beside a station's track) is moved away from it before the track is laid, so that the platform is made (also with the corridor step off); a moved line is simplified (within 5 cm) before the fit, which could not follow a line with a point every 4 m and fell back to the line of OpenStreetMap.
- The first piece of track after the branch end of a turnout stands at the height of the turnout there in the grid height solve too (it was up to 1.5 cm off where a level crossing near the switch pulled the ground).
- A road that crosses two tracks close together (a double track, a station's loop) gets one hump of the crossing block's height over both, not the sum of the two humps (which stood 0.2 m above the blocks in the grid height solve, so that no block was laid); the bed under two such blocks likewise.
- The signals, stations, halts and stops of a railway line that was moved off its line of OpenStreetMap (away from a road, or widened in a curve) are found on that line and put at the same share of the length on the moved line; they were lost where the line moved more than half a metre.
- Rail bridges are placed with their rail top where the track's rail heads stand (0.445 m above the profile), so that there is no step of half a metre at the ends of a bridge; the clearance rows over a road below follow.
- The room a railway keeps from a road beside it grows where the ground falls between them: at least the half of the bed, the width of the slope the ground needs to fall from the rail to the road's edge (a cut at 1:1.5, a fill at 1:2) and 1.5 m for the ditch, never less than the 6 m of level ground.
- A platform is made or left out as a whole: when any of its pieces would stand on a road or on the bed of another track, none of it is made (no lost end ramp, no hole), and the finding (`road_rail_conflict`) is told once with the shortfall of its worst piece; a halt's or stop's platform that has no platform way of its own tries the other side of the track first; the stretch that continues the platform's own track (it shares a node) is not another track.
- The bed of a single track is 5 m wide (9.5 m for double track) so that the ground stays level to the edge of the ballast (the flank of the model meets the ground line about 1.8 m from the centre); `build/report.json` (`rail`) names the clearance fields `clearance_before` and `clearance_after`.
- Railway pieces that the fit lays turned round (a curve piece laid the other way up its line, not only the far end of a bridge) are marked as such, so a pitched piece leans the right way on a grade.
- An abandoned railway (a trackbed, a gravel path on the old line) no longer holds the ground where it cannot be kept: it is interrupted like at a bridge gap (no profile, no bed, no path, 10 m more on both sides) where it stands in water (`rail_in_water`) or where it would need more than 10 m of cut or fill (`rail_earthwork_large`, a valley whose bridge is gone); an active railway keeps its full rules. The bed of an abandoned line ranks below every road family (a road wins where they meet), a bridge over it keeps the clearance of a road bridge over a road (4.5 m, not the 5.5 m over a railway), and in the grid height solve its rows cost what a road's cost and its findings are `road_grade` (the steepest grade and grade change of `build/report.json` are those of the track only). The widening of tight railway curves no longer takes a candidate line that crosses a road a different number of times than the OpenStreetMap line; a crossing that the widened line makes nevertheless (no candidate avoided it, the OpenStreetMap lines do not cross there) is no level crossing: it gets no block, barriers or tie and is reported as `road_rail_conflict`. In the grid height solve the rows of a railway (grade, change of grade, clearance) weigh a thousand times as much, so the track holds its limits where the ground cost of holding them is high.
- Tight railway curves are widened outward: before the track is fitted, a railway curve tighter than the tightest arc of its track set (about 115 m for the standard set, taken from the arcs of the game's models) is widened toward the outside of the bend to that radius, with the ends of the stretch held; the bed and the earthwork follow the widened line, and a curve that cannot be widened that far is left to the fallbacks (the small set for a spur or industrial line, then `rail_gap`). The widening goes outward (an open corner is cut inward only where outward cannot reach the radius) and keeps the heading at the ends where stretches join pose to pose, or else the next stretch takes up the turn, or the join is reported as `rail_kink`; a curve may be widened to at least 0.97 times the arc radius. Later stages (signals, platforms, crossings, bridge spans, height solve) use the widened line. A track whose line goes on into plain track may now end up to 0.5 m off its node when that takes fewer pieces (the next stretch starts where it ends), which brings the pieces per kilometre down; the end of a line, a bridge or tunnel neighbour, a switch and a crossing node still close to 2 cm. `build/report.json` tells how many curves were widened and the furthest move.
- Railway switches get turnouts: a node where three railway stretches meet (tagged `railway=switch` or not) gets `Rail_TrackE_TurnOutL` or `R` (`Rail_TrackSmall_TurnOutL/R` in the small set), on the side the diverging stretch leaves to; the through track runs through it, starts of the stretches after it are at its ports (the through end and the branch end), and a passing loop gets two turnouts with ordinary track between them. Switches that do not fit (a branch angle far from the turnout's, a stretch shorter than the turnout, four ways, a bridge or tunnel) stay plain track.
- Railways get their trackside objects: a `railway=signal` node gets a `Rail_Signals` beside the track, 1.5 m beyond the edge of the bed, on the side given by `railway:signal:position` (`left` or `right` as seen along the way; anything else, such as `bridge` or `overhead`, goes to the right) and facing along the track; a `railway=buffer_stop` gets a `Rail_LineBreak_Concrete` across the track at the node; a `railway=station`, `halt` or `stop` gets a platform of `Rail_Platform_Start`, `Rail_Platform_Segment`s and a turned `Start`, following the curve of the track at the height of its profile. Every `railway=platform` way beside a railway is a platform on that way's side along its nearest line (a way around the track is none); a station, halt or stop with no such way within 40 m gets two platforms of 60 m (game size, not scaled with the map) for a station and one on the right for a halt or stop. Sides are seen along the OpenStreetMap way, `railway:signal:direction=backward` is read, and a narrow-gauge line gets `Rail_LineBreak_Small`; the buffer stop stands with its far face at the node. Beside a double track the platform stands outside its bed.
- Railway bridges: a railway marked `bridge=*` in OpenStreetMap, and an untagged railway that passes over a road on higher ground, gets a chain of the game's rail bridge models (`Rail_Bridge_15_End` at each end, `Rail_Bridge_40` and `Rail_Bridge_15` between) in place of track, as a straight deck on the rail profile that clears the road below by 4.5 m and is tilted with the profile; the track after it starts at the bridge's end. The chain covers the bridge (it may reach one short model past it), a bridge on a curve takes the short models where the long one strays, and a curve too tight for any of them is not built (`rail_bridge_not_built`, no track over the gap); a chain that misses the end of its bridge is reported as `rail_gap`. A double-track line gets the single-track bridge. An abandoned railway that is a bridge gets no bridge: its trackbed (profile, bed and gravel path) ends at the gap and `rail_bridge_not_built` reports it once for the gap.
- Roads and railways that cross are classified: a crossing the OSM data tags (`railway=level_crossing` or `railway=crossing`, also when a road stage moved the road off the shared node, within 5 m), or an untagged one whose two lines keep ground within 1.5 m of each other, is a level crossing and is held at one height in the height solve (the rail's grade limits win, the road gets a hump only within its own limits); the level crossing gets a crossing block (`Rail_Crossing_Block_10` or `_25` by road width, `Rail_Crossing_Block_Small` on a narrow-gauge line) laid on the track and, on roads of class tertiary and above, a `Rail_Crossing_Barrier` on each side. Where a bridge or a junction piece of the road is, no block is laid and the bridge passes over; an untagged crossing over more height difference makes a bridge of the road on the higher ground, and a road bridge over a rail keeps 5.5 m of clearance (a rail over a road 4.5 m); `rail_clearance` reports a clearance that could not be kept, and `rail_level_crossing_step` a level crossing whose two lines stand more than 10 cm apart after the solve (no block is laid there). A crossing inside a junction piece stays level and tied but gets no block; barriers are not placed on roads that are `highway=unclassified` all along between two junctions (the tag does not cut a road in two: a tertiary road that goes on as an unclassified one stays one stretch and keeps its barriers) and stand clear of the track at oblique crossings.
- The terrain is shaped to the railway: a level bed (6 m, 10.5 m for double track) at the height of the rail's profile, with the rail's own slopes (cut 1:1.5, fill 1:2) beside it, ranked above every road, and painted as soil (gravel until the ground has such a layer); an abandoned line gets its profile and bed too. `rail_earthwork_large` reports a cut or fill of more than 10 m at the bed, and `road_rail_conflict` a road finding where the railway holds the ground.
- Railway checks and measures: new findings `rail_kink` (a join of two stretches that the fit could not make pose to pose changes the heading by more than 1 degree; the broken join is told by its heading change as `rail_kink` and by its distance as `rail_gap` only above 2 cm), `rail_in_water` (a railway on ground in water without a bridge, once for each run) and `rail_tunnel_omitted` (an OpenStreetMap tunnel is left out, once for each run); a stretch whose end misses its line before a stretch that was left out is now reported; no railway object is placed outside the map (a chain of bridge models that reaches past the edge is cut and reported as `rail_gap`); and `build/report.json` gets a `rail` section with the kilometres of track and trackbed, pieces per kilometre, the steepest grade and grade change, cut and fill volumes, the crossings, bridges, signals, platforms and the set chosen for each stretch.
- Railway switches and joins (fix wave 3): a stretch that continues the track before it (after a turnout, a bridge, a join of two ways) keeps that track's end pose and finds its way back onto its line over the next 30 to 240 m (a Hermite lead-in that the fit follows) instead of starting again inside the turnout or from its own first point, so a stretch no longer "starts inside a turnout", and a join of two stretches has no gap and no kink where the pieces can follow; the track may stay up to 2 m from the line of OpenStreetMap over the lead-in only (1 m beyond it; measured against the line of OpenStreetMap, not against the lead-in curve, so a lead-in cannot cut across a curving line), and a solved piece steeper than the limit is a `rail_grade` finding in both height solves. A turnout is only laid when the line after it and the diverging line can be fitted from its ports; otherwise the switch stays plain track and the new finding `rail_switch_plain` says why (also a stretch shorter than the turnout, a branch angle far from the turnout's, no turnout of that hand). A stretch that does not fit with the heading of its first segment is tried with the heading of the line over its first 8 and 20 m, and without the slack. A stretch that goes on through a switch may end up to 0.5 m off its node like one that goes on into plain track (the diverging stretch of a plain switch starts where it ends), the end of a line at a cut of the data at the map's edge is no `rail_gap`, and the grid height solve holds the branch of a turnout at the turnout's height as the joint solve does. A stretch that continues a pose that lies off its line (a bridge model that is longer than its line) is fitted from the pose's foot on the line and may stray from the line by the tolerance plus what the pose lies off it (at most 2 m) at the pose, falling to the tolerance by 240 m along it, and a stretch that cannot continue the track before it starts again at the foot of that track's end on its line, not under the bridge or inside the turnout before it (no more pieces held at the ground under a deck); a lead-in is judged at the middle of each arc, not of its chord, and a steep rail piece in a place where the grid height solve already told a `rail_grade` is not told a second time; a yard of a scaled map may hold no turnout (`rail_switch_plain`).
- Railway fixes: a line cut cleanly at the map's edge no longer loses its last piece to a false `rail_gap` (the map's own size is used, not one terrain cell less); the report counts only stretches that carry pieces and the platforms that were made; no platform is laid beside a railway bridge and an abandoned line gets no signals, buffer stops or platforms; the buffer stop stands at its own height and a standard spur laid with the small set gets the small line break; a stretch before one that was left out reports its miss.
- Railways keep gentle grades in the height solve: a new project setting `[rail] max_grade` (default 0.04, valid 0.005 to 0.10) limits the grade of the track, the grade changes by at most 0.5 % from one piece to the next, and a railway does not tilt across. Roads and rails are solved together, in the per-joint solve and in the grid solve, and the track pieces stand at the height of the rail's profile; `rail_grade` and `rail_grade_change` report where the limits could not be kept.
- The catalog of game pieces also reads the rail models (`addons/structures_rail.pbo`, `addons/structures_rail_bliss.pbo`: straights, curves, turnouts, grades, bridges and the objects along a line), with their end points; a missing or unreadable rail archive is a warning only of a build with the rail stage on (a road-only build does not mention it; a rail model that cannot be measured is still a warning). The cached catalog is rebuilt once.
- The vegetation stage keeps clear of railways: the bed of a track (half its width and 4 m for a tree or a bush, as for any
  rail bed), the deck of a rail bridge (2 m beside it, like the deck of a road bridge) and the bed of a line that got no
  track; an abandoned line is kept free as a path is. The catalog now knows the size of a piece of track, a turnout and a
  rail bridge, so that their outline in the editor and in the keep-free mask is the piece and not a 2 m square (before,
  plants stood on the track between two pieces).
- A placed rail model (a piece of track, a turnout, a ramp or a rail bridge) with `earthwork = "fit"` in `edits/objects.toml` now
  gets the ground levelled under its outline, also with the vegetation stage off, as a placed road bridge does: the catalog knows
  the size of the rail pieces (before, such a model had no outline and got no shape). Without the setting nothing changes.
- The vegetation stage knows the railways as lines: hedges, tree rows and single trees beside a railway that the build moved
  follow it, and the forest closes over its old line, as the chapter says (until now only roads were lines).
- Power lines from OpenStreetMap (the stage is not switched on yet, so a build of this version places nothing):
  `power=minor_line` gets the game's wooden poles and wires, `power=line` (high voltage) the game's steel tower with
  six wires and an earth wire that sag 1.5 % of the span; both are kept off roads, rails, water and buildings, with
  the least height over what runs below, a strip through the forest (no tree crown over a small line, 15 m to each
  side of a high-voltage one), editable poles and towers, a `power` section in `report.json` and the `power_*`
  findings.
- Measured tree cover for the forests of the vegetation stage. A project lists GeoTIFF files in `[[sources.tree_cover]]` (0 to 100 percent of the
  ground under crowns, above 100 no measurement) with their credit, licence, `non_commercial` and `low_growth` flags.
  `naves treecover fetch` downloads the tree cover of the map into the `treecover` folder and lists it: in Europe the
  Copernicus Tree Cover Density 2018 (10 m, `--source eu`), listed first, and everywhere the worldwide Hansen Global
  Forest Change data (CC BY 4.0, 30 m, `--source hansen`); `naves fetch` and the editor's **Get missing data** do so
  too, after the land cover, when no listed file covers the map, and the editor's source lists show the files.
  Trees get smaller towards the tree line on the alpine profile (with and without data): no size 3 in the last 250 m,
  only size 1 in the last 200 m, and from 250 to 800 m below it the big trees get rarer, the middle ones taking their
  place (a species with no smaller model keeps its big trees there). Where the cover is measured, the smaller trees
  stand closer and the cover stays that of the data. Where only trees of size 1 may stand, they may stand 2 m apart
  instead of 3 m.
  A map outside Europe that uses the default altitude bands, and one wholly above the tree line without tree cover
  data, get a warning.
  In the default temperate bands needleleaved trees become pines towards the tree line: in the last 500 m below it,
  up to four in five.
  On the alpine profile the sizes of the trees follow the highest measured trees where they lie below the tree line
  (`report.json`: `size_line_m`).
  The patches of the dwarf-pine belt hold 2.4 to 4.8 times as many plants as before, differing from patch to patch,
  and get sparser over their outer 15 m instead of ending in a hard line.
  With the stage on, the default forest is as closed or open as the data says (at least 10 % only within 25 m real
  of the forest's edge), the dwarf-pine belt follows it or is
  assumed above the highest measured trees (the tree line moves there), every listed file is credited in
  `ATTRIBUTION.txt` (non-commercial ones also in `mod.cpp`), `report.json` gets `density_measured_share`,
  `density_by_source` and `tree_limit_m`, and a listed file that is missing or unreadable stops the build.
- The forest floor follows the stand: a cell of forest without an OpenStreetMap `leaf_type` gets the deciduous or the
  conifer floor by the leaf type of most of the species of its stand (dense conifer stands: conifer); the altitude
  band's `broadleaved` share decides only on a tie, for species of unknown leaf type and where a `[[fill]]` of
  `forest` replaces the default.
- Forests and tree groups grow in stands and are spaced by their crowns: a connected wood under 5 ha real, or an
  irregular stand of about 3.6 ha, is a monoculture (95 % of one species) or mixed, young, middle-aged or old, and its
  trees stand `k` times the sum of their crown radii apart (the radius is read from the model's bounding box in your
  install; `k` 0.65 to 0.85, set by `density_variation`; at least 3 m), so oaks stand further apart than spruces and at
  `density` 1 the crowns of a temperate map cover at least half the ground. Cold and dry forests are thinner (`k` divided
  by the square root of 0.8 or 0.48, about 80 % and 50 % of the temperate trees; dense stands are not thinned). OpenStreetMap `species`, `genus` and `leaf_type` of a forest
  area name the species of its stands (a name of fewer than four letters is ignored; a stand keeps its main species where earthwork or the tree line allows smaller trees only). `density` divides `k` by its square root. A `[[fill]]` of `forest` or
  `tree_group` keeps its spacing and density; the old 250 trees per hectare and the size shares 50:35:15 are gone from
  the default forest.
- The forest edge is soft (design 9.9): the distance to the outline is shifted by noise of up to 6 m real either way,
  so that the edge wanders. From 10 m outside it, hedge bushes grow in clumps on grass and meadow (not on scrub,
  fields, orchards, settlement ground or roads); the edge has 800 plants per hectare at 2.5 m spacing, and inside the
  forest the shifted distance never falls below the smaller of the plain distance and 4 m, so that a narrow wood keeps
  its trees; the zones shrink with a wood narrower than 33 m real (the inside distance is multiplied by 18 / its
  half width, at least 4 m, before the noise is added), so that its middle is forest; inside it the bushes fall from 90 % to 30 % of the edge's plants over
  15 m and small trees (sizes 1 and 2, crown radius up to 5 m, of the stand's species) join them; the forest's own
  trees fade in between 10 and 18 m inside, and the undergrowth begins at the outline. In the lowest band of a temperate
  map 6 % of the edge's trees are wild apple, pear or plum trees, 20 % within 300 m real of settlement ground. The edge
  is no longer a band of 15 m real; at half scale it is half as wide on the map.
- The density of the forest edge, the undergrowth, the scrub and a `[[fill]]` of `forest` or `tree_group` varies across
  the map (`[vegetation] density_variation`, 0 to 1, default 0.5): a seeded noise makes woods loose in one place and
  closed in the next. `density` is the upper end; dense stands, belt thickets, rows, lines, single trees, parks and
  orchards keep their density. 0 gives the uniform density of before. The default forest and tree groups use
  `density_variation` for the closeness of their stands instead (see the entry on stands above).
- The small Scots pines of the dwarf-pine belt are the `1f` forest model at full size, sunk by a random depth between
  2.5 and 2.9 m (`[vegetation] belt_pine_sink_m`, a smallest and largest depth, 0 to 20 m, default `[2.5, 2.9]`;
  `belt_pine_scale`, default `[1.0, 1.0]`). The depth follows from the seed and the place. A pine you move or replace
  in the editor gets the depth of its new place when it is a small Scots pine standing in the belt, and is not sunk
  otherwise; `belt_pine_scale` is for generated pines only.
- Scrub follows the altitude bands (no lowland shrubs in the conifer bands, the belt's plants in the dwarf-pine belt,
  none above the last band, thinning towards the tree line; its small trees are the band's own, and the belt's small pines of scrub have the belt's scale and pass `tree_above_tree_line`), the undergrowth and edge bushes of a dense stand are
  needleleaved, and the closed thickets of the belt have larger plants (scale 1.4 to 1.8, in proportion to a `[[fill]]
  dwarf_pine` scale of your own) at 0.8 of the hedge spacing.
  A mapped tree is not planted in a belt of bushes (the Kampfzone excepted), and only the small Scots pines of the belt
  (size 1) pass `tree_above_tree_line` there. Parks and tree groups keep their trees in the gaps of the thinning forest
  below the tree line.
- Dense pine stands and a tree line for each climate: a second noise marks stands where the forest below the tree
  line keeps its full density and holds conifers only (spruce on a cold map, pines on a dry one, on its shady slopes),
  the alpine dwarf-pine belt has closed thickets and covers more ground (about 35 % small Scots pines and 65 % spruce
  bushes), and the cold and dry climates have their own tree line with a belt of their own.
  `[vegetation] tree_line_profile = "alpine" | "boreal" | "dry"` sets
  another profile than the climate's. A stand grows only where the band has a tree the profile's rule accepts, so a
  band of your own without spruce (cold, dry) or without conifers (alpine) has no stands and keeps its own species.
  `tree_above_tree_line` now accepts only the small pines in the belt.
- The vegetation stage's tree line wanders: bands use an effective height (real height plus a seeded noise and a slope aspect
  term), neighbouring bands mix over 100 m, the forest thins out and its trees shrink over the last 250 m, and above it a
  belt of dwarf pines (the new `dwarf_pine` preset; a `[[vegetation.band]]` may now hold `bushes` without `trees`) ends in
  nothing, which grows only on grass, meadow, scrub and forest ground (not on rock, tarmac, settlement, water
  beds, farmland, orchard ground, sand or bare soil, nor on snow except on a cold map or with the boreal profile); the default temperate bands gain the belt from 2000 to 2300 m and
  the tree-line band has density 1.
- A `vegetation-tags.toml` beside `naves.toml` replaces or adds entries for the game's own models in the shipped tag file that says what each game
  plant model is (species, size, stand, climate, hedge, fruit, riparian); `vegetation_model_missing` and
  `vegetation_model_untagged` report tags and game models that do not match. It is read when the vegetation stage runs.
- The vegetation stage (forests, scrub, orchards, vineyards, parks, tree rows, hedges, tree groups, single trees,
  riparian strips and scrub under power lines, placed on the map as built, hedges and roadside trees moving with the
  roads, edits of trees kept by place) is built; the Vegetation chapter of the manual
  documents it. Its settings in `naves.toml` are read and checked when the project is loaded: `[vegetation]` with `seed` and `density` (`naves new` writes it),
  `[[vegetation.band]]` (which trees grow at which real height; replaces the default bands of the climate) and
  `[[fill]]` (replaces one of the thirteen presets), and the build checks the result with `tree_on_road`,
  `tree_in_water`, `tree_on_rail`, `tree_in_building`, `tree_above_tree_line` and `vegetation_followers_dropped`.
- The map has a **Trees** layer (Objects level) that draws the generated trees as marks when the view is closer than
  2 m per pixel, and a tree can be selected, moved and taken away there.
- Short loops that leave a road and come back to it are not placed (`road_bypass_dropped`; `road_bypass_kept` names
  a loop that stays and why).
- The finding `overlay_end_above` names the end of a road that does not lie the 5 cm under the road that runs on
  where it leaves that road's band, where the two meet without a junction piece: the height solve could not hold it
  there, because the crossing's height is given (a levelled crossing of a bridge) or no plain piece of road lies at
  the band's edge to add a joint to. The message gives how far the end lies above the road (or how far under it,
  when that is less than 5 cm) and names the road it ends on; a road of another level that only passes nearby is not
  compared. An end that a family's end cap ends is read where the cap's road is still visible, which is where a driver
  sees the road end: the line at which the cap's texture has faded to half, or the cap's fully faded edge for a dirt or
  gravel road. The opaque part of the cap lying on that road and the faded tail behind its visible end are intended.
- The finding `overlay_end_shows` names the end of a road under another one (where they meet without a junction piece) that no place hides wholly, with how far its corner shows beside the other road and the angle at which the two meet. The cause is a flat angle, a road fitted at its other end to a junction piece (its start keeps the default depth), or an arriving end whose last piece cannot be placed to the metre (depths are tried in steps of 0.5 m and the search stops early). A road that ends there with its family's end cap is no longer reported by this finding at all: such an end is placed where the cap brings the road's visible end onto the road it ends under, which is what the official maps have, and a cap whose visible end does not reach that road is a `road_gap` instead (see below).
- A ground class that your edits painted on at least 16 square metres of a terrain tile gets a material slot of that
  tile before the other classes. When a tile has more edited classes than slots the build warns `ground edits in
  tile X,Y use more ground classes than a tile can draw` and `build/report.json` counts those tiles in
  `ground.ground_edit_merged`.

- The Ground level paints its ground cover: **Paint** (`B`) paints the class the selector shows and the edge the
  settings say, **Edge** (`R`) sets how soft the edge between two classes is, **Shift** erases back to what the map
  decided, and `,`/`.` (and Alt+wheel) change the brush's size. One drag is one stroke and one undo step in
  `edits/ground.toml`, and the map's ground is decided again at once; the selector lists *Automatic* and every ground
  class with its own colour, and the panel counts the painted areas and strokes.

- **Area** (`V`) on the Ground level fills a ring, a rectangle (a drag) or a circle (Alt+drag) with the class and the
  edge of the settings. A click inside a painted area selects it, so its class, the width of its soft edge or Delete
  can be changed, each as one undo step; while the level is active every area's ring and every stroke's capsule are
  drawn on the map, the selected area in the accent colour.

- Ground cover edits in `edits/ground.toml`: strokes and areas that paint a ground class (`tarmac`, `sand`, ...) or a
  soft edge over the decided ground, in latitude and longitude, `radius_m` in real metres and `edge_m` in map metres.
  They apply in ascending id order after the lots and the paths and before the road beds, `"auto"` puts the class or
  the width back, the build counts them in `build/report.json` (`edits.ground_applied`, `ground_off_map`,
  `ground_unprojected`), and the editor and `naves mcp` show them without a build.
- MCP tools for the ground edits: `ground_list`, `ground_stroke_add`, `ground_area_add`, `ground_area_change` and
  `ground_delete` list, paint and take away a ground class, a soft edge or both, marked `by = "ai"` and written to
  `edits/ground.toml` at once; in the editor each is one undo step, and the map's ground follows the change at once.
- The project file takes a [weather] section: temperature limits and a table of real monthly weather.
- Maps with real weather credit Open-Meteo and Copernicus in ATTRIBUTION.txt.
- `naves weather fetch` fetches real monthly weather from Open-Meteo; `naves fetch` and the GUI's missing-inputs fetch
  get it too. A fetch refused by the free API's rate limit waits a minute and tries once more.
- A map with a [weather] section gets real monthly temperatures, cooling with height by humidity, weather chances, rain
  or snow, wind and temperature limits.
- A cold or a dry build warns `world_pack_missing` when the install has no Sakhal or Nasdara folder: the world class
  the map inherits from it (`Sakhal`, `Nasdara`) is not in the client, so the map does not load there. The warning
  names the climate, the folder (`sakhal/Addons/worlds_sakhal.ebo`, `nasdara/addons/worlds_nasdara.ebo`) and the
  addon (`DZ_Worlds_Sakhal`, `DZ_Worlds_Nasdara`); the ground materials of those classes already fall back to the
  Livonia ones (`ground_material_missing`), but a world class cannot.
- The clean-up can bend the end of a side road that meets a through road at a flat angle (outside 70 to 110 degrees, the through road nearly straight) by one arc of the tightest curve of its surface and a short straight stretch so that it meets the road at a right angle and the junction piece fits, moving the junction along the through road by at most 30 m, with the findings `road_join_squared` and `road_join_not_squared` (with the reason) and `roads.simplify.joins_squared` in `build/report.json`; the in-game check picks the largest moves as sites of the category `squared-join`.
- The in-game road check picks the two largest changes of the island step (`island`, by the largest move of a junction) and of the carriageway step (`carriageway`, by the run in metres) as sites, and `road-sites` adds seven named fixed sites of the Berchtesgaden example at terrain size 2048 (A, B, Bahnhofstrasse, the station, the St 2097 lens, the B 305 pair, the kept roundabout).
- Pairs of junctions 6 to 12.5 m apart can be merged into one crossing (a second pass of the junction merge, with a
  bend limit of 30 degrees; a pair whose connecting road runs on through both junctions only up to 10 m, reason
  `through`).
- The clean-up can merge the two carriageways of a divided road that disturb each other (one-way roads of one family and layer that run against each other within 20 m for at least 30 m) into one two-way road on the middle line (where the two parts the merged road ends in one junction and the roads that go on are joined to it), with the findings `road_carriageways_merged` and `road_carriageways_kept` (with the reason) and `roads.simplify.carriageways_merged` in `build/report.json`. Two bridges or tunnels become one only if they are twins (the same layer, within 16 m, parallel, at least 80 % of each beside the other); the step is switched off in this release; once it is on, a build logs a hint to refresh the OSM copy if it has no one-way road besides roundabouts and main roads (motorway, trunk, primary).
- The clean-up can collapse traffic islands (a slip road drawn as a triangle at a junction) onto the through road, in up to three rounds, with the findings `road_island_collapsed` and `road_island_kept` and `roads.simplify` in `build/report.json`. A road marked `naves:keep=yes` keeps the place as drawn.
- Roads know their one-way direction: the OSM tag `oneway` (`yes`, `true`, `1`, `-1`, `reverse`; a roundabout and a motorway are one-way without it) is kept with the way, read into every road feature and stretch, and splits a stretch where it changes; nothing is built differently yet. Refresh the OSM copy of a project to get the tag. After the refresh, a `modify` or `delete` edit of a way that has a `oneway` tag reports `edit_original_changed` once (the original's fingerprint now includes the tag); the edit is still applied.
- The ramp of a levelled crossing is dropped: OSM `highway=*_link` ways (motorway_link, trunk_link, primary_link, secondary_link, tertiary_link) are kept as a `link` flag on the road and its stretches - they still map to the class they belong to - and after the level crossings are made, a chain of link stretches whose two ends lie on the two roads of one levelled crossing (on their `<id>/level<n>` pieces or on what those are chained to through a node where two stretches meet) and on no other road, and that lies wholly within 300 m of the crossing, is removed from the graph: the ramp that brought one road up to the other has nothing to do there. The build reports each dropped ramp as `ramp_dropped`, at the middle of its line. A ramp that serves a third road at either end, and one with a held, bridge, tunnel or roundabout stretch, stays.
- A tunnel of at most 40 m that a bridge crosses is built as an underpass: the tunnel stretch becomes an ordinary road below the bridge (it keeps the surface, the line and the pieces of its surface), so the bridge is placed over it and keeps its clearance, instead of leaving the tunnel out and treating the road beside the deck as ground level road whose ground then covers the deck end. A longer tunnel, and a tunnel that no bridge crosses, stays a tunnel as before. Every underpass is reported as `tunnel_made_underpass`, with the stretch, the bridge and the place where the two lines cross (the pieces of a short underpass carry the id of the stretches it continues, so a finding placed by the underpass' own pieces stood at the map's first point), in the road findings.
- A road below a bridge that is shorter than a piece of its surface keeps the bridge's clearance like any other: the pieces that cover it start in the stretches it continues and carry their id, so a 5.8 m track under a bridge was in no piece of its own, `build/report.json` said `"placed": false` for it, no clearance row was made, and the bridge stood at ground level over it (Berchtesgaden bridge 258387240 over the tunnel 258387244). What the road below of a crossing is, and which chain of the height solve is not tied to the deck near it, is now the road through the stretch (the chain of through roads `chains` puts it in), not the stretch alone; a stretch's own pieces are looked at first.
- A junction piece the placement refuses is a finding of its own: `junction_angle_overlaid` stands at the crossing and names the piece, the roads and both angles with the limits a piece fits - how far the side road leaves the through road's axis (70 to 110 degrees) and how far the through road bends within the piece (less than 10 degrees).
- The ground has the classes of the ground design: snow, sand, meadow, scrub, farmland, orchard, a conifer and a
  deciduous forest floor, settlement and water bed beside grass, rock, soil and tarmac. OpenStreetMap's ground tags
  (`natural=grassland`, `landuse=meadow`, `scrub`, `farmland`, `orchard`, `forest` with its `leaf_type`, ...) are read
  for the first time; where ground areas overlap, the smallest decides, and two of the same size in the order they were
  read in. Every class has an average colour for the satellite image, and the classes the data decides show up in
  `build/report.json` and in the GUI's ground shares.
- Two settings place the ground lines: `[ground] grass_line_m` (2100 m real, replacing the fixed grass line) and
  `[ground] snow_line_m`, which falls back to the snow line of the climate (2900 m temperate, 1200 m cold, 4500 m dry).
  Above the snow line the ground is snow where no source covers it, and where the land cover decides a cell and
  calls it bare ground, grassland or moss (`WorldCover` codes 60, 30 and 100): the land cover is summer data and
  calls a mountain summit bare ground at every altitude. Every other land cover class keeps its class above the line,
  and so does an OpenStreetMap ground area, which is decided before the land cover, except rock: a ridge drawn as
  `natural=bare_rock`, `scree` or `shingle` above the line is snow, a meadow drawn there stays a meadow.
- The map ships its climate's weather and temperatures: the mod carries a mission script
  (`scripts/5_Mission/naves_climate.c`, a `modded class MissionBase`) that answers the game's world-data lookup for
  the map's own world name with the climate's `WorldData` (`EnochData`, `SakhalData` or `NasdaraData`) and music
  registry (a subclass per world, `Naves_<world>_WorldData`, that names no player restricted areas: Sakhal's
  warhead storage file does not exist on another map). Without it the game gives a world name it does not know Chernarus' weather, temperatures and music
  (`MissionBase.InitialiseWorldData`). The world's `config.cpp` gains `class CfgMods` with `type = "mod"`, a
  `missionScriptModule` pointing at the mod's `scripts/5_Mission`, and `requiredAddons` lists `DZ_Scripts`. The
  mission's `cfggameplay.json` is neither written nor read: it only carries a server admin's overrides, and the game
  reads it only with `enableCfgGameplayFile = 1`.
- A world has a climate: `climate = "temperate" | "cold" | "dry"` at the top of `naves.toml`, `temperate` by default.
  It picks the weather of the map: the world class the terrain config inherits. A project file without it loads and
  saves as before; an unknown value is refused with the allowed ones named.
- The climate picks the world class (`Enoch`, `Sakhal` or `Nasdara`, with that class declared next to `CAWorld` as
  before, and its own world addon in `requiredAddons`) and the material of every ground class: Livonia's `en_*`
  surfaces for a temperate map, Sakhal's grass, gravel and two forest floors for a cold one, Nasdara's dry grass,
  stony ground and pine floor for a dry one, snow and sand in every climate and the worn `en_tarmac_old` for tarmac.
  A class whose surface pack the install lacks (the Sakhal or Nasdara DLC folder) is drawn with a texture that is
  installed: the Livonia material of the class, and for snow and sand, whose surface comes from a DLC pack in every
  climate, the material of their nearest class (snow as rock, sand as soil). The build warns
  `ground_material_missing` once per pack, naming every class and the surface it got.
  `requiredAddons` now also lists the surface packs the tile materials of the map use, sorted and each once.
  `build/report.json` gains `ground`: the climate, and `ground_class_merged`, one entry per class a tile had no slot
  for with its share of the map.
- Soft edges between ground classes (`[ground] edge_m`): the terrain mask interleaves the two classes in the band
  with white-noise dithering (the game draws one layer per point), and the satellite image blends their colours.

### Changed

- **One generation of the roads runs at a time in the editor.** Ctrl+R, a road edit or a changed setting while one runs stops
  it, and one new one starts with all changes. Before, each ran to its end beside the others. The level says when it waits for the
  stopped one.
- **MCP:** a call that the client cancels stops waiting, and stops the generation or build that only it wanted.
  `objects_list`, `object_edit` and `bridge_replace` no longer start a generation; they say when the roads are being generated.
  With `naves mcp`, calls that need no roads no longer wait for a generation.
- A project with the experimental `height_solve = "grid"` and water is warned that the two are not fitted to each other.

- The corridor step finds the lines, lakes and water areas near a place by their boxes, with the same output: a map with
  many streams, roads or lakes no longer pays for every pair of them.
- The corridor step measures the lines of a group once and not again for every round, attempt and part of its second pass
  that starts from the same lines, with the same output.
- The corridor step measures its roads, railways and reaches on all threads, with the same output for any number of them.
- The search for a way of the streams off the spurs they are drawn over is faster, with the same output: it asks only the
  lines and lakes near a place, and gives a line up as soon as it is sure to be worse than the best one.
- Planting is faster: the Berchtesgaden example is generated in about 92 s instead of 126 s on two threads, with the
  same plants. This helps every build and every **Ctrl+R** in the editor.
- The count of OpenStreetMap features (the build report's `osm.kinds` and the MCP `osm_kinds`) has feeding places
  (`amenity=game_feeding`) and hunting stands mapped as areas in `point_object`. Nothing is built from them yet.
- The water's banks stand at most a metre above the ground at their crest on the terrain grid, whatever the grid, the cross slope or the angle of the river (a lake backing a reach up excepts); the cut beyond a bank starts at its crest so no ditch forms behind it; only the bed, the banks within the channel's top width and every lake vertex are held, and a road or track that shapes the ring outside it under the surface is reported as `road_in_water` / `rail_in_water`.
- On a steep reach the ground on the centre line of a stream or a creek no longer stands over its water: a vertex of the bank's crest holds the bank top where it lies along the reach instead of the nearest sample only, and the bed is dug to its full depth under the bank top at the places where the mesh of the game would read the ground higher (the bank top falls fast there). The Berchtesgaden example at `terrain_size = 2048`: stream samples over the surface 653 to 0 of 19,793, creek samples over the bank top 1,669 to 0 of 28,678, 0.37 million m3 more cut.
- In the grid height solve a track beside a river keeps the height it has without water: the corners of every cell the track's bed crosses are the track's wherever the water holds one of them, not only the vertices within the half width of the bed, so a river bed held beside the track no longer pulls it (36 of 296 joints of the active lines moved by more than a centimetre, up to 0.97 m, on the Berchtesgaden example; now none by more than 0.3 m). Without water nothing changes.
- The water's finding that a road or a track shaped the bank beside a channel (`road_in_water`, `rail_in_water`) is made only where the road or the track lowered the bank, no longer where the carve itself left it under the surface and the road raised it.
- The crest of a channel's banks takes the diagonal neighbours of its bed as well as the four beside it, in the level solve and in the carve alike, so that an oblique bed that steps from vertex to vertex on a diagonal has no gap in its crest. On the Berchtesgaden example at `terrain_size = 2048` it costs 0.8 million m3 more cut (13.2 million m3) and the lowest crest lowers the levels a little further (the most 22.1 m on a stream, 20.5 m on a creek).

- **A road keeps its side of an abandoned trackbed when the corridor step moves it**: the trackbed (laid as a path on the
  old line) is a member of the step, held where it is drawn, and asks the roads for the room of a path. Before, the step did
  not see it, and a road moved for a railway or a river could weave across the old line (the example map: 7 more
  road-trackbed crossings, one road crossing it 11 times instead of 5). A road that still lacks that room after the step is a
  `corridor_exception` that names the trackbed as the holder. The trackbed asks nothing of a track, a waterway or another
  trackbed. A build without an abandoned trackbed is unchanged.
- Builds are about a third faster again without changing the output: fitting road and railway pieces reuses the segment window and defers exact distance and heading calculations to the winning segment, and height-profile solving checks which junctions belong to a road once per road instead of at every joint.
- Fitting road and railway pieces is about a third faster without changing the output: each step of the beam search drops candidates outside the cost margin before sorting and deduplicating, and skips the midpoint check when a piece makes no progress.
- Builds are about three times faster: a road or railway stretch whose fit inputs are the same as an earlier one in the same build (a later round of the road placement, the depth search of an end under a road, the rounds of the rail fit) reuses that fit. The output does not change.
- The warning about an outdated navigation mesh now speaks of the new objects of the world, not only of roads.
- The dwarf-pine belt grows on rock up to 35° of slope, not only on grass, meadow, scrub and forest ground: above the
  grass line the procedural ground is rock, so the belt now reaches its top (2300 m) on the alpine profile. Steeper rock
  stays bare.
- The road that runs on at a crossing without a junction piece is held on the junction's plane where it passes, at
  every joint of its own that stands in for an entry or an exit of the junction's patch: before, only the nearest of
  two such joints was held and the other kept the road's own grade, so that the road was up to half a metre off the
  plane where the other road ended on it, and that road, held 5 cm under the plane, rose through it (the
  `road_conflict` "Two roads want heights 0.6 m apart" of the Berchtesgaden example at (4412, 6472)).
- Where a road ends on a road that runs on and the game has no junction piece for the two (a T), the ending road now
  lies under the road that runs on whatever their surfaces: before, a better-surfaced road that ended on a worse one
  lay on top of it and cut it, which looked like the side road ending in the middle of the through road. A crossing
  where both roads run on (an X) keeps the ranking: the better-surfaced road lies on top and the other is cut under
  its edges.
- The end of a road that stops under another road is cut at the depth that hides it best: the depths are searched on the road's own line in steps of 0.1 m, and the part is then fitted at the best depth and at the depths within 3 m of it in steps of 0.25 m, also closed onto the cut, so fewer ends show beside the road they end under. A family that has an end cap ends there with it now, as the official maps do. The cap is placed by the line at which its road is still visible — the distance along the cap at which its texture has faded to half of the road's alpha, measured per surface: 3.39 m for the motorway, 2.30, 1.96 and 1.97 m for the two asphalt roads and the town street, and for the dirt and gravel roads, which fade out over their whole length, the cap's fully faded edge, as the maps have it (0.45 of the half width from the centre line). Where the two surfaces look alike (their textures' mean colours differ by no more than 2 ΔE, as the town street and asphalt 1 do), that line goes into the middle of the road that runs on, between 1 m inside its near edge and its centre line, and the two roads read as one; where they differ (the street on asphalt 3, any asphalt on gravel), it goes 0.5 m inside that road's near edge, so that the ending road reaches it without a gap while only the nearly transparent part of its cap lies over it, and no hard line shows across that road. The cap's fully faded end stops at that road's far edge. The run before the cap is shortened by its 6.25 m and fitted to that cut; where the cap does not fit (a road too short before the crossing, or a flat angle at which the cap cannot reach both), the end is cut square as before. A road whose surface has no cap is not changed.
- A road that ends in a small turning loop (a loop through its own node, smaller than its surface's tightest arc or 10 m on the map) is no longer laid out as a larger loop whose end lies under the road it started from, which looked like a roundabout: the loop is left out and the road runs on to its centre (new finding `road_loop_collapsed`).
- Where roads meet without a junction piece, the end of the road that stops lies wholly under the other road: both corners of its square end at least 1 m inside the other road's edge, also where the two meet at an angle or the other road bends there. Before, an end could stop at the edge (its cut face showed) or stick out beside the other road where they met at a flat angle. The road that stops now also lies 5 cm under the other road across its whole width, not only at its end: before, a road coming down a slope onto another could rise through it by a few decimetres before its edge. The depth of the end is searched and an end that no depth hides is placed where it shows least and reported as `overlay_end_shows`; a road fitted at its other end to a junction piece keeps the default depth. On a steep bank a road that only passes the crossing is held there only where the ground lies within a metre of the held height, so that it does not cost extra dips and grade breaks; a road that ends there is held whatever the earthwork costs, so that its last metres follow the plane under the road that runs on instead of rising through it. Neither is held at a crossing whose height is given by a levelled bridge.
- Existing projects now get soft edges of 8 m between ground classes by default, so the mask and the satellite image of
  every map change on its next build. `[ground] edge_m = 0` keeps the hard edges of before.

- The agents' guide (the MCP tool `guide`) lists the tools by what they are for instead of one line each; each
  tool's details are in its own description, which every MCP client gets with the tool list.

- A lot is painted tarmac only where its own OpenStreetMap `surface` tag says paved. A lot that only the roads inside
  it, its access road or a street beside it made paved stays painted soil, as every paved lot was before: those tags
  describe the road, not the lot. Painted tarmac competes for one of a tile's four materials like any other class
  (`SurfaceClass::Tarmac` from a lot now reaches the layer set) and is drawn with soil where it does not make the four.
- Each terrain tile picks its own four ground materials: the four ground classes with the largest share of the tile,
  the largest in slot 0 (black in the mask), then the rest in descending order, ties by the order of the classes. The
  tile's material lists those four and leaves its spare slots empty. A class the tile has no slot for is drawn with
  its nearest class (meadow, scrub and orchard as grass, snow as rock, the two forest floors with each other, sand,
  farmland, settlement, water bed and tarmac as soil) and keeps its own colour on the satellite image. Tarmac is a
  ground class like any other now, and the fifth mask slot by alpha is gone: a mask has the four colours black, red,
  green and blue, and the satellite colour of a pixel is always the colour of its ground class. The build counts the
  merged pixels per class in the layer set for the `ground_class_merged` report.
- OpenStreetMap's ground tags win over the land cover: a drawn meadow is a meadow even where ESA WorldCover says
  cropland, and a drawn forest is a forest floor. The land cover decides where OpenStreetMap draws nothing. A drawn
  forest decides its floor over the whole area it covers, clearings included: the forest outline that keeps an
  OpenStreetMap meadow free and adds a forest WorldCover misses (design 5.3) comes with the vegetation.
- The clean-up collapses traffic islands, merges pairs of junctions 6 to 12.5 m apart and bends side roads that meet a road at a flat angle to meet it square: the three steps are switched on after an in-game check of the Berchtesgaden example. The merge of divided roads stays switched off (the merged roads looked worse in the game).
- Two dirt tracks meet without a junction piece: the game's T piece for them (`kr_t_mud_mud`) is a white concrete slab that looks out of place on a track, so the catalog leaves it out and the tracks are overlaid (the higher one runs on, the other ends under its edge).
- A junction piece is used only where the roads meet it the way it is built: where the side road leaves the through road at 70 to 110 degrees and the through road turns by less than 10 degrees at the crossing (6.25 m either side of it). Everywhere else the roads are overlaid as for a pair of road types without a piece - the higher road runs on, the lower one ends under its edge - and the build reports `junction_angle_overlaid` with both angles.
- A low bridge over a small stream is a fill with a culvert instead of a bridge: where nothing but streams, ditches and drains of at most 2.5 m pass under a bridge (no water area, river, canal or road below), its line stands less than 6 m above the stream's original ground (however low, a bridge level with the ground too), and the install has the concrete pipe, the bridge becomes plain road on an embankment (`bridgekind::BridgeKind::Culvert`, kind `culvert` in `build/report.json`) and `bridge_culverted` says so, with the number of pipes the fill needs and their scale where it is below 1. The terrain is not cut for the pipes: each is scaled down to the room under the road (never narrower than the stream, never larger than the model) and placed as an object (`naves_core::culvert::pipe_objects`), end to end along the stream, its top 0.5 m under the road line but never above the stream's ground. A pipe is placed only where it shows, its top at least 0.3 m (`bridgekind::PIPE_SHOW_M`) above the stream's ground; where it would lie buried (the usual case, the elevation data has no stream beds) the road is still the fill but crosses the stream on the ground without a pipe, and `bridge_culverted` says so.
- At a levelled crossing the higher-ranked road keeps its height: where the bridge's road ranks at or above the road it crossed (the order the junction height solve uses), every piece of the levelled bridge now keeps the line of the whole bridge - the straight line between the original ground at the bridge's two ends, at each point along it - and the junction at the crossing takes that line as its given plane, so the lower road climbs or falls to the bridge and the terrain is filled or cut to meet it. Before, each piece was held to the line between the original ground at its own two ends, one of which is the crossing, where the original ground is the lower road's: a primary road's bridge over a track in a 6 m cutting dipped 6 m to the track. Where the road below ranks higher the pieces still follow the ground at their own ends and the bridge comes down to the lower road.
- A bridge that stands less than 10 m above a road it crosses is no overpass any more: both roads are cut at the crossing and meet in one node, an ordinary junction, and the bridge's road is built as plain road held to the bridge's own line with the terrain flattened up to it, so the two meet level (`bridge_levelled` names both roads and the height the bridge stood at). Water under a bridge keeps it an overpass whatever its height, and so does a crossing 10 m or more below its line, which keeps its clearance as before. A bridge with nothing underneath it in the data at all - no road below, no water and no gap of 10 m or more between its line and the original ground under it - is plain road on an embankment as well and gets no model and no panels: the choice no longer tries a model for it, so `build/report.json` lists no fallback for such a bridge. A bridge is measured against a deep gap of `bridgekind::LEVEL_MAX_M` (10 m) instead of `dips::BRIDGE_DIP_M` (8 m); the dips stage keeps its own 8 m.
- A bridge model is no longer laid over a road that stands above it: a model's deck (half the model's width plus half a piece of another road's surface plus a metre) must stay clear of every other road of the map, other than its own road, the road it grows into and the roads that pass below it, but only where that road's ground is higher than the deck's. A road that ends beside the deck, runs along it, or meets the bridge where its deck grew past the junction used to leave its ground held in the deck (the finding `bridge_buried`); now the growth goes to the other end, the next model is tried, and a model that every placement would put under such a road's ground is left out with `<model> would lie under the ground of the road <id> beside it, X m above its deck` in `build/report.json` (an unknown height there counts as a conflict). A side road that forks off at the deck's own level, in a cutting below it, or that only leaves the node a deck's end stands on is no reason against a model, so a bridge whose side road forks off level at the deck's end keeps its bridge model again; the height a road is measured at is the original ground at its points, and the deck's is the line between the ground at the ends of the part, as for the posts of a model.
- A bridge model may leave a road that bends: the 5 degree turn limit for a model's growth is replaced by a sideways one. A model's deck is laid straight on the chord between the ends of the road it covers, and the model is used where the road under it stays within 2 m of that deck, so a bridge whose road turns by more than 5 degrees at its ends, or whose own line bends, gets a model instead of an embankment or a panel grid as long as the deck stays near the road. Where the deck would leave the road at the placement the table gives it, it is laid with all of its growth at one end. The room beside a bridge is the road it grows into less 1 m, whatever its turns, and a model that does not fit says so in `build/report.json` as `<model> would leave the road by X m` (it said `would lie on a line that turns by X degrees`). The room a dip bridge's span may reach still ends at a 5 degree turn.
- A bridge over water is no longer filled across it: a stream, river, canal, ditch or drain under a bridge, and a water area on its line, count as something underneath, so the bridge gets a model (or a chain along the curve) over the crossing and keeps an embankment before and after it. That such a bridge is split into `<id>/before`, `<id>` and `<id>/after` turns the road around the part into ordinary road, which the dips stage fills up to the bridge line, so the road no longer follows the gap down; the bridge's stretch keeps the bridge's id, so `edits/objects.toml` replacements and the report still find it. `build/report.json` says for every bridge whether the road around it is an embankment (`on_embankment`), and a bridge on an embankment without a part is held to its own line between the ground at its two ends.
- A bridge that bends over what passes underneath it, and is too bent for one model, gets a chain of up to four straight bridge models along its curve: each at its own size on a chord of the line, the next one starting where the one before it ends and turned by at most 7.5 degrees against it. Such a chain is never laid over a road below (that stays a panel grid), since the openings under a bridge are measured along one straight line.
- An OpenStreetMap bridge takes a bridge model at its own size grown into the road at both ends, else plain road on an embankment; a model shorter than its bridge lies over what passes underneath it, and concrete panels are what is left when neither works. No bridge and no panel is ever scaled, and a bridge too short for the room and the turn its model needs is no longer a panel grid but an embankment.
- A project opens with the Roads and Paths layers switched on, so that the generated roads are drawn as soon as they are placed; before, every layer started off and the map showed none of them until a layer was ticked in the stack. A choice of no layers in the settings is kept.
- The left panel opens with the active level: a bar in its colour, its number and name, and what it is about. It replaces the headings Project, Terrain and Ground.
- The left panel is cut into sections that fold with a click on their title: Place, Map size, Satellite imagery and Sources on level 0, the item list, what the level has to say and the earthwork shapes on the others. Level 0 lists no items, the earthwork shapes leave the item list for a section of their own (folded at first), and file lists show the file name on one line with the path in its tooltip.
- The right panel is cut into the sections Base map, Levels and, while something is selected, Selected; the box Problems is now called Problems on the map (the count stays on the Problems tab).
- The window draws with wgpu (Vulkan, Metal or DirectX 12) and starts again with OpenGL when no usable graphics card is found; Ctrl+Tab then says that the 3D view needs one. `naves build` and `naves mcp` need no graphics card.
- The road catalog reads the game's road archives, and `naves build` unpacks them for `binarize`, inside Náves (the `dayzmake-core` library) instead of by `dayzmake inspect`, `cat` and `unpack`; only the models the catalog needs are read, never the whole archive, and an unusable archive is an error naming the file.
- The terrain images are converted to PAA inside Náves (the `dayzmake-core` library) instead of by a `dayzmake img2paa` call; the result keeps the colour tags the game needs.
- The signing keys are made, the mod PBO is packed (`config.cpp` rapified) and signed inside Náves (the `dayzmake-core` library) instead of by `dayzmake keygen` and `dayzmake build`; `build/logs/dayzmake-build.log` and `keygen.log` are gone, and the PBO and its `.bisign` are the same bytes on every build.
- The road models are read inside Náves (the `dayzmake-core` library) by a new reader that reads some bridge and road pieces the old one skipped (28 roadways, 21 Geometry LODs and 45 animated or material models in `structures_roads`, `structures_bliss` and `structures_industrial`), so bridges and panels can differ on an existing project. The cached road catalog is read again once.
- Search in the item list matches words in any order, also in file names and model paths.
- The item list scrolls quickly through long lists; an index on its right edge jumps to a group, and Up and Down move through the items.
- Road pieces in the list show their shape and say what they are: straight, curve with radius and angle, end, junction, bridge. The file name moves to a second line.
- The map moves with a right drag too, as in Workbench; a right click without moving still finishes a line.
- Switching to another agent in the chat keeps the conversation, and the new agent gets it with your next message.
- The chat starts its agent as soon as the panel is open, so that its model and its other settings can be chosen before the first message; an agent that stopped is not started again by itself, the next message or **Start again** does that.
- Settings → Agent and the manual say plainly that, while access is on, any program you run can use the open editor through `naves mcp --attach` (the entry holds no secret and the bare attach falls back to the newest editor).
- Edits of generated objects live in `edits/objects.toml` in latitude and longitude and follow their object by place when its name changed; `edits/overrides.toml` is still read, and the editor moves it into `edits/objects.toml` the first time you change an object, keeping the old file as `overrides.toml.migrated`. The moved edits are a step of their own, so undoing your first object edit leaves them in place.
- A bridge replacement is laid at the model's own size: it is never stretched or shrunk to its span, and a model longer than the span reaches into the ground at its ends. The Scale field and "Fit the bridge to the span" are gone from the span's properties, the MCP tool takes no `scale`, and a `scale` in an existing `objects.toml` is ignored.
- A ditch (`waterway=ditch`) and a drain (`waterway=drain`) count as water under a dip, so a dip over one is reported as `road_over_water` and left alone instead of being filled; a ditch or a drain tagged `tunnel=culvert` is not water at the surface. The water lines that road planning crosses stay as they were.
- A bridge of concrete panels is laid from panels at their own size: no panel is scaled any more (the scale in the report is always 1.00). There are `ceil(length / 3 m)` panels along the bridge, so the grid reaches into the road at each end by up to 1.5 m, and the fewest abreast that make it at least as wide as the road, so a grid is never narrower than its road.

### Removed

- Náves no longer needs the `dayzmake` program: every call to it runs inside Náves now. The settings key `tools.dayzmake` (and the old `tools.armake2`) and the variables `DAYZMAKE` and `ARMAKE2` are ignored; old settings files still load and the keys are dropped when the file is saved. The External tools tab has no dayzmake row, and a missing `dayzmake` can no longer stop a build or the road layers.
- Packaging: the Debian package description no longer lists dayzmake as a requirement (collected for `debian/changelog` at the next release).

### Fixed

- **The road of a ford no longer takes the water of its ford down.** Depending on where the pieces of the road began, the
  stream at the ford came down by up to half a metre under it.
- **A map with railways and piped streams but no roads builds again**: its concrete pipes counted as roads, and the build
  stopped because `binarize` found no road network.
- **Edits of concrete pipes work**: a pipe under a road, or a slab that carries a road before a short deck,
  is gone when you delete it, and is that one object at its height when you move, turn or replace it. Before, the pipe
  stayed, a moved one stood there twice, and an `orphaned_edit` came with it.
- **A cancelled call of an agent leaves no stale roads**: when it had started the generation, the roads from before
  your last edit came back and passed for the current ones, so that `objects_list` and `object_edit` worked on
  old objects. They ask for the roads to be built again now.
- Many short bridges over one closed stretch of a river no longer slow the build down: slabs are tried at eight ends of decks at most.
- Rivers that OpenStreetMap draws right beside each other no longer keep the build busy for minutes: the fitting of the water's
  pieces has a limit.
- **Roads no longer stop at a river where the bridge is tagged as a driveway**: a driveway or parking aisle with a
  bridge that is the way from one road to another is built as a road, with the driveways that lead to it. An aisle in a
  car park, or one that only comes back to its own road, stays painted. It used to be
  painted, and the two ends of the road met on the bank or in the water. This changes maps with such bridges.

- **A road is no longer folded at a junction where it makes room for a railway or a river**: where both halves of a road
  moved to the same side and the junction between them stayed, the road made a V there, with a hole in it. It leaves the
  junction as one line now. This changes maps with railways.

- **`bridge_culverted` counts the pipes that were laid**: a build no longer says "with 4 culvert pipes" where the road
  as built was too low for any. This changes the text also without water.

- **A culvert fill gets its pipes**: the road beside the stream was held to the water's bank
  top right up to the fill, which lowered the fill by 2 m, so that no pipe could be laid under it.

- **A road is not moved across a railway for water**: where the widened curve of a railway already cut a
  road, the corridor step could move the road for a river across the line OpenStreetMap draws for the track, and two
  false level crossings were made. It now holds such a road, and a level crossing is made only where the road as drawn
  crosses the track as drawn.

- A grey piece of the 7 m road (`asf3sakhal_*`) that is placed by hand lies like the brown one of its shape: its middle is
  at the point it was placed at, and the ground is shaped to it unless the model says otherwise. It lay up to 12.5 m
  beside the point. A world with such pieces and no other road is checked for a road network like one with brown pieces. **A map that has such pieces already gets them in another place**: check them after the next build.
- A track, path or service road with `naves:earthwork=no` (**Shape the ground to fit** unticked) that the build cuts out of
  the bed of a railway keeps its ground on both sides of the cut. Before, the ground was shaped to the parts that were left
  all the same. With the water stage on, this also holds for one cut out of a river's or stream's bed.
- A grey piece of the 7 m road that you placed by hand and that is missing in the game's archive is named in the build's
  warnings, also with the small streets off.
- A road that ends under a road it has left before, such as a loop that comes back under its own start, is laid to its
  end. It could stop after a few pieces at the place where it crosses itself, without a finding.
- The models of a `[[fill]]` may be written with `/` as well as with `\`. Before, a model with `/` was planted, but its tags
  were not found: trees kept the distances of bushes, and beetle traps stood in forests of broadleaved models.
- A model placed by hand stands on the ground as the game draws it (two triangles per cell). At sharp edges of the
  terrain it could hang or sink by up to a few metres. The same holds for the pad under a road part placed by hand
  and for a pole model of your own.
- Trees and bushes of the vegetation stage stand with their foot on the ground. Before, the middle of the model was put
  at ground height, so that a big spruce stood about 12 m deep in the ground. The forest is now taller. The dwarf pines
  of the belt keep their look: the default of `belt_pine_sink_m` grows by the depth they had by mistake.
  In a project with its own `belt_pine_sink_m` the pines stand about 1.9 m higher than before; add that to both numbers
  to keep the look. No depth may be more than 20 m, so a range that ends deeper than about 18 m cannot keep it fully.
- A click beyond the edge of the map places no model and says why. Before, it stored one that the build left out.
- Moving an object of the build that is replaced by another model no longer drops the replacement: such an object stays
  where it is and the status line says why.
- An edit that the agent makes of an object of the build while you drag it on the map stays; the drag no longer
  overwrites it.
- With dayzmake-core 0.7.3 a chosen mod whose `addons` folder cannot be read is reported as unreadable with the reason,
  not as a mod without PBOs, and a placed MLOD model with Edit LODs, or with `autocenter` outside its Geometry LOD, stands
  where the map shows it.
- Every model that can be placed builds: a model of any archive of the game (a house, a plant, a prop) is copied from
  the DayZ game install for `binarize` and removed again. Before, such a build failed with "Cannot open object", and
  a world with only placed models failed for a road network it cannot have.
- A placed or replacing model stands where the map shows it: its origin, not its bounding centre, is at the chosen
  point and on the ground (plus the height offset). Before, it sat lower by the height of its centre and was shifted
  sideways, and the map drew the outline of a model around the point. A pole, tower, pipe or wire that you place from
  the list, or put in the place of a road object, stands this way too, and so does a piece of track, whose outline and
  pad (`earthwork = "fit"`) lie where the track does. Road pieces, junctions, bridges and panels, and the poles,
  towers, pipes, wires, rails and water that the build generates, are placed as before.
- A world with only a power line builds after a pole was replaced by another model, and so does one with only railways
  or water; both failed for a road network they cannot have.
- **A buried bridge deck held by a railway's ground says so**: `bridge_buried` ended in "held by the road" with no
  road named.

- **A road cut out of a water's channel says so**: `corridor_road_dropped` named it a railway stretch, with the track's
  clearance.

- A map with water builds in a real install: the game's water models (`addons/water.pbo`, `addons/water_bliss.pbo`) are
  unpacked for `binarize`, which else stops at `Cannot open object`.

- **A water sheet that ends in the air at a `tunnel=culvert` way is told**: only the ends a road's culvert made were
  read. An end that lies under another piece of water is not told, and the finding says how many ends of the reach are
  open.

- **A culvert inside the bed of a wide river leaves no ridge there**: the ground on the culvert's line was kept out of
  the river's bed and stood 2 m over it.

- **The stream pieces beside a culvert no longer move with the maths library**: where a road crosses a stream squarely,
  the end of the stretch left out fell exactly on its limit, and the last bits decided it, so two machines built worlds
  whose pieces stood 0.25 m apart.

- **A road zigzagging on a stream no longer wipes it out**: the stretches that close crossings join end at most 80 m
  from where the first one starts; beyond that only the water under each road itself is left out, so the stream stays
  between them and no road is dug through.

- **A road or railway beside a pipe is not held to water that is not there**: a `tunnel=culvert` run of a stream or
  river raises no road towards a bank top and reports no track as standing under it; the open rest of the same waterway
  still does.

- **A finding of a road below the water at a culvert no longer says that it stands in the water's bed**: there is no bed
  there; it lies below the water beside it.

- **A catalog without a water piece of a class says so for each class**: the message was de-duplicated on "holds no"
  alone, so a catalog that held no river piece and no stream piece told the reader only of the river, and the stream's
  reaches were laid without water without a word. One line per class now, as the field's doc already said.

- **The findings of the visible water reach the build's report**: the pieces stage made its `water_leak` findings — the
  trough that does not close within the crest of its channel — and its `river_wider_than_pieces`, and they were dropped
  on the way into the report: on a real map 184 of the one and 244 of the other were made and none was said. They are
  the build's findings now, sorted with the rest.

- **The water of a map with nothing to place is laid as well**: a project with no road and no lots to shape never read
  the catalog of the game's pieces, so the water stage's pieces and lake planes were made against no model at all and the
  map came out with no visible water: the catalog is now read for the water stage alone too.

- **A water tie the grid height solve cannot keep is the water's finding, not the corridor's**: a tie of the water that
  the solve gave way on was reported through the rule of the corridor's bank ties, as a road that cannot come to a
  track's height, with the track's words (40 of the 66 such findings of a real map stood at a water tie). It has its own
  slack rule now, `road_in_water`, and says how far the road lies below the bank top.

- **A railway's height does not depend on the water in the grid height solve**: the solve bound every footprint vertex
  to the water surface, railways included, and gave the railways' own solve the vertices the water holds, so the ground
  under a track followed a river's bed (371 of 416 rail joints of a real map differed from a build without water, up to
  5.72 m; 2.00 m at the river on the test map). A track is a constant for the water and for the roads: the water gives
  its bed no row, the beds hold none of its vertices, and the build leaves its bed as the solve made it. Where the
  track's bed lies under the water surface, `rail_in_water` says where and how high.

- **The grid height solve reports a road or a track over a bed the water holds**: it cannot move such a vertex, and said
  nothing where the joint solve reports `road_in_water` / `rail_in_water` (a line's height more than 0.3 m from the bed).
  The build now compares what each line wants over the held beds with the ground the water dug, with the joint solve's
  tolerance and words, one finding per 50 m square.

- **The grid height solve reports a water tie that lands on no joint**: a tie of the water more than 4 m from any joint of
  the road made no row and was dropped in silence (92 of the 360 ties of a real map), while the joint solve reports it. The
  grid solve now says `road_in_water` where the solved ground at the tie's place lies under the bank top of the water.

- **The ground the water dug away from the roads stands in a grid build**: the grid height solve reads the original
  ground, and outside the ground it held for the water the build took the original ground as well, so a cutting the carve
  dug through a rise was put back (8 of the 2,417 vertices a river cut through a crest on a test map, the worst 1.09 m
  over its bed; 74 of 5,642 on the map of the review, the worst 0.94 m). The solve now returns the vertices the corridor
  shaped, and everywhere else the build takes the dug ground.

- **The slope between a railway's bed and the road beside it keeps the beds it crosses**: that ground is shaped to one
  slope from the one to the other after the grid height solve, and it read only the ground the user shaped by hand, so the
  vertices the water had dug under it were filled back to the ground's height (30 of the 72 the water holds there on the
  fixture of the fix, the bed 2 m deep). It now reads the water's beds as well, and a bed keeps the height the water gave
  it.

- **A bank on a hillside stands on the first vertices outside its bed, and the apron falls from there**: the crest of a
  channel used to be wherever the class's 1:1 or 1:1.5 profile reached the grid, so on a cross slope of 20 % or more the
  downhill bank was left on the falling apron, under the water's surface (1,182 of 13,746 samples of a real map had the
  water more than 0.5 m over the lower side). The crest now lies on the ring of vertices just outside the bed, at the bank
  top and at most `BANK_BUILD_MAX_M` above their own ground, and the apron of a built bank falls from it at the class's
  slope. Where a lake's backwater holds the water above the ground the cap does not apply: the channel is built to the
  water's own surface, which is the lake's.

- **A lake's dug bed and shore are held against the roads and the rails**: the carve dug the bed, but no lake vertex was
  marked as the water's ground, so a road across a lake filled the bed back up (972 lake vertices by more than 0.3 m on a
  real map, 717 of them above the lake's level) and a road beside it shaped the shore, with nothing said about it. A lake's
  dug vertices now stand as a channel's bed does, and a road that fills one is reported as `road_in_water`.

- **The water's bank ties reach the height solve of a build with no railway**: they were handed to the solve only when a
  track was placed, so in a build with no railway no tie of the water reached any road: a road cut through a
  stream's bank top stood in the water with nothing holding it and nothing said. They now reach that solve in every
  build, in the second solve of a build with dips as well, and a tie the road cannot keep is reported as
  `road_in_water`. The corridor's own ties between two roads stay the track's solve's alone, so a build without
  water is unchanged byte for byte.

- **A line of any length is fitted, and a long one costs seconds**: a fit refuses nothing for its length, so a stretch of
  kilometres on a large map — terrains go up to 131 km a side and 32 km is common — is fitted where a length cap used
  to end the build with an error, or leave the stretch without track. A line up to 3.5 km is searched by the step-ordered
  beam as before (3 km of rail 4 s; the work grows with the square of the length, 12 km would take 68 s and 20 km two
  minutes); a longer one by a search that works the line by progress, 150 states per 5 m, so the work is linear in the
  length (6 km 0.35 s, 12 km 0.85 s, 20 km 2 s on four threads: the candidates of such a line are closed on the threads
  too). Bounding the beam's spread by a window or by holding the leaders back cost the fit (a stretch without track),
  and a search by progress that keeps a cost margin starves itself; neither is in it. The fits of lines up to 3.5 km
  are what they were bit for bit, which is every line of the Berchtesgaden example (4 041 fits, the map's output
  unchanged). The fits of the longer ones differ from the beam's; on 20 lines of each length of the golden's generator
  the mean largest deviation of rail is 1.43 m at 6 km against the beam's 1.39 m and 1.52 m at 12 km against 1.41 m
  (8 % worse), that of road 2.10 m against 2.37 m and 2.43 m against 2.70 m (better). Fits cached by an older version
  are fitted again (`FIT_EPOCH` 3), and the golden's 6 km rail case changes. The fuzz case fits lines of up to 700 m and at most 490 000 m² of squared lengths per unit:
  a unit of the target is worth more when it is fast, and the three slow units of 2026-12-19 are seeds of the target now.
- **A widened railway curve over the end of a road drawn ending at the track is a `corridor_exception`**: OpenStreetMap
  draws such a road as a dead end within its half width and 5 m of the track (the rule the clearance counts as a crossing
  at its foot); the widened curve passing over that end was reported as a `road_rail_conflict` (a defect of the step). It
  is now a `corridor_exception`, with what to do about it. A road that goes on at a junction there stays a conflict.
- **A junction moves at most 20 m in any direction, and the report says how far a line went sideways**: the corridor
  step bounded a junction's move by 20 m on each axis, so a junction could go 28 m on a diagonal; the move's length is now
  bounded. A road moved by both passes of the step went up to 22 m from its drawn line, since the second pass had the
  whole 20 m again; the second pass now has only what the first left, so the 20 m bounds the move from the drawn line, and
  a junction goes no further than the road at it with the least move left.
  `corridor.moved` in `build/report.json` gains `sideways_m` (how far the line went sideways from its drawn line, which the
  20 m bounds) beside `furthest_m` (the displacement with the slide along the line); a road counts as moved to its limit
  (`AtLimit`) by its sideways move, and the findings that say how far a road was moved aside give the sideways move.
- **The track is no longer lost when it is fitted again after a cut**: the placement after bridge spans were cut into the
  railway's lines widened the curves the first fit had chosen once more, which moved the curve, the end of the track there
  and every stretch that continues from it; a 1.1 km stretch whose curve lay at the tightest arc of its set could then not
  be fitted any more and was left out. The lines the first fit chose are now kept as they are, and a stretch that its chosen
  line no longer carries falls back to the widened curves of its line of OpenStreetMap. The count of widened curves no
  longer counts a curve of the second fit again.
- **A road between a railway and a stream is held over the reach of every partner**: a road squeezed between a track and
  two streams (or one stream drawn as two lines) was reported as a `corridor_exception` only along the nearer stream and as
  a `road_rail_conflict` along the rest. A `corridor_exception` now covers the road as far as any of the lines beside it
  reaches. Track that stands on such a road is named in the exception's note only over the part of the run the exception
  holds; the rest of the run stays a `rail_piece_on_road` finding, with the metres held and not held.
- **A road beside a track on a hillside is given the room the build measures**: the corridor step asked of a railway–road pair
  a clearance plus the width of the slope between them (up to 6 m), the build measured `max(6 m, 2.5 m + slope + 1.5 m)` from the
  track's centre to the road's edge, up to 15 m, so a road moved as far as the step asked was still up to 3 m short. Both use
  one function (`railclear::edge_room`) for a railway and a road now; other pairs are unchanged.
- **Ties of a road to one track bench are held at their own places (joints height solve only)**: two or more ties that snap to
  one joint and ask it for track heights within what a 4 % track rises between them asked one joint for two heights (a road 0.1
  to 0.3 m off the track's height, `road_rail_conflict`, and a level crossing without its block). The road's height at such a
  tie is now read between the two joints that bracket it. A tie alone on its joint, or in a group that asks more than a track's
  grade can (a bridge's approach), is held as before, and the grid height solve (`NAVES_HEIGHT_SOLVE=grid`) snaps as before.
- **Track on a road is reported for every metre no exception holds**: a rest of up to 10 m beyond the part that holds a run was
  counted as held and appeared in no finding. A `rail_piece_on_road` that is partly held now stands in the largest part no
  cause holds, not at the first piece.
- **Bridges far apart are no longer built as one deck after the corridor step cut a road out of a railway's bed**: the
  cut left the road graph's list of junctions pointing at the wrong roads, and the bridge fit joined bridges that do not
  meet into one deck hundreds of metres or kilometres long. A deck has one height, so the roads around it were lifted or
  cut tens of metres off the ground (Berchtesgaden 2048: 614 `road_far_from_ground`, a 12.5 m bridge built as 1954 m of
  panels), and which bridges were joined changed with small moves of unrelated roads. The cut and the move now make the
  junctions again, and bridges are joined only where their own ends meet.
- **The corridor step no longer ties a hairpin into a knot**: where it pushed one leg of a hairpin onto the other (a river
  beside one leg, the other held), the tip turned back on itself within a few metres, the road placement could not follow
  it and ran the road's pieces up to 120 m off its line, onto a bridge and into the water, with no finding. The part of the
  road around such a knot now keeps its drawn line and the group is solved again, like a part that would go into the water.
- **New finding `corridor_knot` (warning)**: a road or railway the corridor step moved whose line is still tied into a knot
  after it was held and solved again is reported with the place and how far the line turns there, once per member and only
  for the solve the step keeps.
- **The corridor step caps a road's move by the shortfall near each place, and judges water by depth**: a road may move at
  most the largest shortfall within 60 m of a place plus 3 m (a junction arm is carried as far as its junction is moved
  for), so a 20 m detour for a 5 m shortfall is refused while a road short over its whole length moves fully. A moved point
  may stand in a water area or its margin only if the road was drawn at least as deep there; what a refused or discarded
  solve found is no longer told in the report.
- **The corridor step holds a corner only where it could fold, and no longer detours a road for a short shortfall**: the
  corner rows now bind only the two legs of a drawn tight corner within the reach of its arc and bound the difference of
  their offsets, so a hairpin moved sideways as a whole moves freely. A road whose move is longer than its largest
  shortfall plus 3 m is held and the group solved again, so a 5 m shortfall no longer becomes a 20 m detour.
- **A road the corridor step moves is kept out of water areas**: only the part that would go into a lake or pond (with a 6 m
  margin) is held, a ford is exempt only where it crosses the water, and an end that would follow its road into the water
  stays put. A road that is in water in the end is reported as `corridor_in_water` (warning).
- **A road or railway the corridor step moves no longer doubles back on itself at a corner**: a line drawn with a corner
  (a hairpin, a right angle, a junction bend) that the step offset to the corner's inside by more than the corner allows
  took a spike of up to 180 degrees there. The offset on the inside of a corner now grows along the legs no faster than the
  corner lets it, the line is offset along the bisector of the legs at a corner, and the bend rows hold a corner drawn
  tighter than the family's arc to the bend it was drawn with.
- **The corridor step no longer moves a road or railway into water drawn as an area**: a road or railway that its solve
  moved into a lake, pond or river area it did not stand in stays where it is drawn, and the group is solved again; one that
  fords an area by the drawing is not held.
- **The parts a cause holds reach the findings, and one run is no longer explained twice**: the step's split was made on
  its own runs and the build's `corridor_exception` findings and `road-analysis`'s `SUMMARY`/`EXCEPTION`/`SHORT` lines
  still explained a whole clearance run (the map's 146 m run of 1343869452 / 257338874 at (5716, 7102) was one 146 m
  exception whose message said "over 10 m"). A clearance run is now cut against the parts of the step's exceptions of its
  pair that overlap the run's own extent along its stretch (`CorridorReport::overlaps`,
  `generate::cut_clearance_run`): each part is a `corridor_exception` of its own length and place, and every uncovered
  rest is a `road_rail_conflict` of its own. No metre of a run is covered twice, so a part that lies beyond a run explains
  it no more (the 66 m run at (5981, 6977) printed the 24 m part's message twice).
- **A `corridor_exception` explains only the part of a run its cause holds**: the cause was taken at the worst sample of
  the run, so a 146 m run was "held by a crossing" because 20 m of it were, and the other 126 m — a `road_rail_conflict`
  in truth — hid behind it. A hold's own extent (a bridge's deck with its approach, the ten metres each side of a
  crossing, a kept way's whole length) is intersected with the run now, a squeeze reaches as far as the run of the other
  side, and what no cause covers stays a run without exception: the same pair gives several exceptions where several
  causes cover parts of it (`Run` carries `from_m` and `to_m` along its member, the sample's own place). The number of
  `road_rail_conflict` and `corridor_exception` findings rises, because a cause no longer speaks for a whole run.
- **A platform that is not placed explains the runs of the tracks around it**: the corridor step's clearance runs against
  `platform of <stretch>` are a `corridor_exception` with the cause `Platform`, held by the stretch the platform lies
  beside, so they are no unexplained shortfall any more; the platform's own finding stays and says that the roads beside
  it could not be moved far enough for its room (it said "the road never moves", which the corridor step made false).
- **A squeeze reaches as far as the two runs lie along each other, measured between their extents**: the reach was measured
  between the two runs' worst samples, so two long runs that lie along each other with their worst places far apart were no
  partners, and a partner that did not overlap the run at all covered its whole length. The nearest distance between the two
  runs' extents on the shared member decides the reach now, and no overlap means no cover: the rest of the run stays a run
  without exception. The partner's extent is read onto the run's own line from the member that partner is measured along
  (it was read from the other line of the run).
- **The other side of a squeeze is a run that lies beside this one**: `squeezed` took the first run of the shared member it
  found, however far along it was, and named a stream or a road 300 m away as what holds a road between two lines. Only a
  run within the reach a neighbour sample is found in (the pair's room plus 20 m) is a partner now, and of those the
  nearest one is named.
- **A `corridor_exception` is matched to a run by the way, not by the stretch**: a line OpenStreetMap splits at a node is
  two stretches of one way, so the room a run of the placed track lacks beside one of them is the run the corridor step
  made for the other. Such a run is no `road_rail_conflict` any more, and the exception that explains it names it.
- **No bank tie where a bridge or a tunnel carries one member of a pair over or under the other** (the corridor step's
  height solve): a road bridge over a track and a track under a rail bridge used to be soft-tied to the other line's height,
  so the deck was held down to it and the clearance as well as the road's own finding were the tie's instead of the
  crossing's. A tie is left out only where the pair is **grade separated** there: the line OpenStreetMap draws as the
  bridge or the tunnel, and, at each of its end nodes, the one arm that carries on straightest through it, as far as the
  25 m that lead up to it reach — and that bridge crosses the tie's partner over or under it. The bridge, not the tie's
  own stretch, is what has to cross the other line: a bridge is a way of its own between two ways that go on, so the tie
  at a bridge's approach never crosses the other line itself. The line below is read the same way: a tie between the deck
  (or its continuation arm) and the stretch the deck crosses falls, and so does one against the arm that carries that
  stretch on at an end node within 25 m of the crossing, for as far as 25 m from the crossing reach — a line that
  OpenStreetMap splits just below a bridge is one line, and its far side is under the deck too. The clearance rows of the
  crossing then decide the heights
  alone (`rail_clearance`, `road_rail_conflict`). A bridge of one of the lines over a stream, a side arm at a bridge's end
  node, a hold that stops short of the crossing and a **level** crossing keep their ties, because a road there has to come
  to the track's height anyway (the 60 m window around a crossing that the first draft of this rule used is gone). The
  height solve's ties were made from members that carried no hold at all, so the rule had nothing to see: they are given
  the bridges and tunnels of the lines, each over its whole stretch and over the 25 m that lead up to it.
- No railway bed is shaped under a piece of track left out on a road, so the bed no longer cuts into the road there (also in the grid height solve, which lays no bed rows under them).
- A buffer stop stands at the end of the last piece of track made where the pieces at the end of its line are left out on a road. A buffer stop that would stand on a road (a yard's end in a road's mouth) is pulled back along its track off the road, up to 40 m, and told (`rail_piece_on_road`); further and it is left out.
- No piece of track stands on a road's surface outside a level crossing: a piece whose centre line runs inside a road's surface over 4 m (or a quarter of a shorter piece; a road along or over the track where the line could not be moved away; never within 15 m of a level crossing of the line or of a rail bridge's end, nor where the solved track stands more than 1 m above or below the road) is left out and told (`rail_piece_on_road`); only a run of at most 3 such pieces or one at a dead end of the line is left out, a longer run is kept and told with its metres.
- A road bridge whose road crosses a railway at one height just beyond its end ends at least 6 m from the track (half the crossing block and a road joint): the bridge gives the metres it needs back to the road, unless water under it would be left uncovered, and its model no longer grows over the track (the report's bridge says "shortened ... to end clear of a level crossing").
- The crossing zone of a road over a railway ends at its reach: 4 m were added to it twice.
- Only a road that really ends (a dead end) within 5 m of a railway is a crossing at its foot, at the angle of its last 10 m; a road stretch that ends at a junction beside the track goes on as the roads there and is a road beside the track.
- A road that crosses or ends at a railway at less than 11.5 degrees runs along it: it is a road beside the track there and has no crossing zone (it was given the zone of a crossing at 11.5 degrees, up to 50 m on each side, so a road wandering across the track close beside it was not short).
- `clearance_after` in `build/report.json` (`rail`) is measured with the crossings of the lines of OpenStreetMap, as `clearance_before`: a laid line that cuts a road it did not cross is no longer excused there by a crossing of its own.
- A build of a world with railways (rail stage on) or with a culvert pipe no longer stops at `binarize`: the archives of the rail models (`structures_rail`, `structures_rail_bliss`) and of the pipe (`structures_industrial`) are unpacked on `binarize`'s `P:` drive like the road archive, and the signals, platforms, crossing blocks, barriers and line breaks are placed by the path of their model, not by a class name `binarize` cannot open.
- A second `object_edit` over MCP of an object that was already moved keeps the place the build first made the object
  at, as the editor does. Before, it recorded the moved place, so that after a move of more than 25 m the edit no
  longer found its object and was reported as `orphaned_edit`. A second move without `yaw_deg` also keeps the turn
  of the first; before, it could turn the object back.
- `naves build` gives `binarize` the models of `addons/structures_industrial_bliss.pbo` when the world has one (for
  example a placed model from `dz\structures_bliss\industrial`), as it does for the other archives.
- A setting that is changed while `naves landcover fetch`, `naves osm fetch` or `naves weather fetch` downloads (in
  the editor, say) stays: the fetch added to the settings it had read before the download and saved those. A weather
  fetch during which the map was moved now writes nothing and says so.
- A setting that is changed in the editor while **Get missing data** or an import runs no longer takes the files that
  the run has already listed off `naves.toml` again.
- A project whose land cover was fetched on Windows opens on Linux: `naves.toml` now holds the path of a fetched land
  cover file with a slash, not with a backslash.
- `naves fetch` and **Get missing data** keep every file they fetch in `naves.toml`: when several inputs were missing,
  a later fetch took the entries of the earlier ones off the lists again.
- A map with a concrete pipe under a road builds: `binarize` could not open `misc_concretepipe.p3d`, because
  `addons/structures_industrial.pbo` was not unpacked for it, and the build stopped. It now also finds a model that
  `binarize` could not open when the message starts in the middle of another line of its log; such a build passed with
  the model unread.
- The road models are unpacked for `binarize` from `addons/structures_roads.pbo` in any case (`Addons`, `.PBO`), as the
  catalog of road pieces already reads them; such an install stopped the build.
- A road that ends under another one with its end cap and whose visible end does not reach that road is reported as a
  `road_gap` ("The end of road ... does not reach the road it ends under: 1.4 m short"), with the distance from that
  road's edge and the position of the cap's visible end: before, only the cap's faded edge was compared, so an
  asphalt or town road whose cap had faded out early stopped a metre or more short of the road it ends on without a
  word. A dirt or gravel road, whose cap is placed by its faded edge, is unchanged.
- Dead-end caps (`*_6konec`) were laid the wrong way round: the road met the cap at its faded end, so a strip of bare ground showed between the last piece and the solid part of the cap. The road now enters a cap at its `le`/`pe` edge, where the game draws the road surface; the cached piece catalog is rebuilt once.
- An end under another road that stops short of it is reported as `road_gap` ("does not reach the road it ends under") instead of `overlay_end_shows` with a distance (9 to 202 m) that no end under a road can show; the start of a road is reported only if the road gets pieces.
- The in-game road check waits 240 s for the first acknowledgement of a run and 40 s for the later ones
  (`NAVES_ACK_TIMEOUT` sets the first in whole seconds): a map whose world class is `Sakhal` or `Nasdara` was still
  loading its sound sets after 40 s, and the run gave up before the mission polled. It also removes the
  `@naves_<world>` and `@NavesCam` symlinks a killed run left in the DayZ install at its start, and only those: a
  folder or a file at that path still stops it.
- `ground_material_missing` names only the classes the map uses: a temperate map without a flake of snow on it
  warned about the Sakhal pack and a cold map without bare rock warned about Sakhal's gravel, although no tile named
  either texture. The warning is filtered by the classes the tile palettes of the map name
  (`layers::LayerSet::classes`), and a missing pack that none of them needs is not mentioned at all.
- A bridge model that starts right behind a junction lies on its own line again: with no room for a road between the junction's port and the bridge, the deck was laid on the port's heading, 10 degrees and more off its line where the side road leaves at an angle, so that its far end missed the road behind it by metres (5.4 m at bridge 39674984:475604412-475604413 on the Berchtesgaden example, where that road then reported a `road_gap` of 5.6 m). The deck is now turned about the port towards its own line, by 10 degrees at most; the road meets the deck at the port with that turn, a `road_kink` finding where it is more than 5 degrees. The same where the chain is walked the other way: a run whose last bridge model ends at a junction port, with no room for a road between the deck and the port, is turned about the start of the deck's line towards the port, by 10 degrees at most, so that the deck lies on the line through the port instead of about a metre beside it (0.87 m where the side road leaves at 98 degrees).
- `bridge_end_at_junction` is no finding for a bridge that is plain road (an embankment or a fill, with no model and no panels): there is no part whose end a junction could sit on, and the junction there is what levelling a low crossing or filling a bridge makes on purpose. A full map build reported the finding with the reason `no_room` for every piece of a levelled bridge, and for every other bridge built as an embankment or a fill.

- A bridge model keeps a junction's area free: where the road it grows into ends at a junction (three or more
  stretches meeting there), the model stops a junction's hold (4 m) plus half the widest road piece there short of that
  node, instead of a metre, so a deck no longer ends inside the junction's area, where the junction's ground covers the
  deck end and the road between the two cannot be fitted (a gap at the deck's end, or `bridge_blocks_road`). A road that
  ends at a dead end or in another stretch keeps the metre it kept before, and the room a bridge span over a dip may
  reach is unchanged. Only a model keeps the junction's area: a panel grid is still lengthened into the road beside the
  bridge by what the road below it lacks, a metre before another bridge, a tunnel, a dead end or a junction, so a grid
  over a road below keeps the road below passing under its deck again (a grid that kept a junction's area as well lost
  that lengthening and blocked the road below: 15.0 m of a 21.0 m road instead of 0.4 m).
- A road beside a bridge keeps a model off it only where its ground really stands above the deck's: that height was compared with the deck's at the road's map coordinate instead of at its station along the deck, so on a map far from the origin (a bridge at 1700 m easting and beyond) a deck that is not level was measured far past its ends. A road at the deck's level was then reported tens of metres above or below it, a model was kept off a bridge it fits, or laid over that road's ground, and `build/report.json` said `<model> would lie under the ground of the road <id> beside it` for a road that is level with the deck. Such a road is now measured where it enters the deck's footprint.
- The finding `bridge_buried` names the road that holds the ground above a bridge: it said that it was the first three roads of the strip of the chain that was solved last, which can be roads a kilometre from the place it names. It now names the up to three roads of that strip nearest to that place, nearest first, and never one of them twice.
- The in-game check takes usable shots again with the DayZ client of 2026-11-30: the client draws its window at the size of the player's `DayZ.cfg`, so the check makes its headless output that size and scales the shots, instead of photographing the window's top-left corner.
- The in-game check (`tools/ingame-check`) puts the player's key presets back: the game started without the player's mods
  rewrites them without the mods' keys. A preset that anybody else may have changed stays as it is, and the player's
  version is kept in the out folder. Only one check runs at a time for a profile folder and for an out folder. It needs
  coreutils 9.5 or newer.
- One imagery file that is missing or unreadable no longer costs the editor its map: the map opens without the
  satellite base, a banner over the map names the file, and the Problems tab lists it.
- The map no longer shows stripes beside the map: where the view reaches past the map's edge, the base map is one plain dark colour instead of the edge rows and columns drawn over and over, and the Too steep to walk and Terrain changes layers draw nothing there. `render_topdown` of `naves mcp` draws the same.
- The status line of level 0 no longer says "Press 1 to read the terrain": the levels are generated on their own, so it says that and that a digit goes to a level.
- A terrain that cannot be read, or roads and objects that could not be generated (also for missing DayZ tools), are listed under Problems on every level; before, only the panel of the level said so.
- A road generation in the editor that crashes says so on the Roads level ("The roads cannot be built") instead of showing "Placing roads" for good.
- `naves navmesh` passes the ground at the middle of the map to the generator as the island-filter seed, because the
  data server of `DayZDiag` reports the seed at height 0 and the filter only looks 30 m around it: with the seed at
  height 0 it found no polygon on a map whose ground is far from the water line, skipped the filter and left
  isolated islands walkable. The seed is written to the world config and to `build/report.json`; `naves navmesh`
  reads it there (for `--server` and `--capture` too), says when a project has no report to take a seed from, and
  says when the filter was skipped.
- V and C pick an earthwork shape when none is picked. Buttons and fields have no edge in the dark theme; checkboxes
  keep theirs. The ground colours follow a terrain edit at once.
- An agent that ends while it starts offers **Start again** instead of **New chat**; what it printed stays above the field.
- An empty argument row in Settings → Agent is no longer passed to the agent program, and an argument that is not
  empty reaches the program exactly as it stands: the row no longer cuts the spaces off its ends.
- Stopping an agent no longer holds up the editor while it leaves, and on Windows the whole tree of programs the
  agent started is ended with it.
- Ending the agent in the editor ends the programs it started too, also when the editor closes.
- The agent's standard error is kept and logged without the editor's token and endpoint, also when an agent prints
  them JSON-escaped as its JSON log does with a Windows pipe name.
- An agent that floods the editor with output is held back, and the chat keeps at most 64 MiB of text.
- When the editor's connection did not start, the chat says so instead of saying that the setting is off.
- A cancel that arrives while the agent is still starting sends nothing: the prompts that wait are dropped, and the
  chat says so for each of them.
- Copy connection writes `naves` as the command when your `PATH` finds this program, like the Add buttons.
- A car park or other lot over ground you shaped by hand is reported.
- After a turn the editor reads `edits/terrain.toml` and `edits/objects.toml` again as well, and the edit files that an
  agent changed in one turn are one undo step; switching agent access while an agent runs says in the chat that it
  lost the editor.

### Added

- Experimental grid height solve (`naves_core::gridsolve`): solves the terrain vertices around the roads in one problem;
  new finding `bank_too_steep`.
- Project setting `[roads] height_solve = "grid"` builds with the experimental grid height solve; `build/report.json`
  names the solve used.
- `naves fetch [DIR]` fetches every input the project lacks in one run — elevation (Mapterhorn), land cover (ESA
  WorldCover), the OpenStreetMap data (Overpass API, then imported) and imagery (one Sentinel-2 scene) — and leaves
  the kinds that have a file on disk alone, so a project with its own tiles gets only the rest. A listed file that is
  missing is reported by name; when its kind is fetched anyway (it lists no file that is on disk), the file the fetch
  writes takes its place and the gone entry comes off the list (`elevation: replaced dem/… (not on disk)`), while a
  fetch that fails keeps the list as it was. A kind that fails is reported and the others are fetched anyway. The
  editor offers the same as **Get missing data** at the top of the Sources section, in the background, and `naves
  new` and the manual's first steps point at it.
- The map has an **Objects** layer on level 7, on by default: the outline of every generated object (road pieces, junctions, bridges, placed models) and the deck of every bridge, in the dark road ink over a light fill. `render_topdown` of `naves mcp` takes it as `objects`. Before, the generated objects were drawn only when edited or selected.
- While a level of the editor is generated, its row in the stack shows a spinner in place of its number and ends with "generating", and the head of the left panel says the stage ("Placing the roads, 3 of 5 stages"). A level that could not be generated shows `▲` and "failed", with the reason in the row's tooltip and under the head.
- `naves osm fetch` downloads the OpenStreetMap data of the map's area from the Overpass API into
  `osm/overpass.osm.pbf`, lists it in `sources.osm` and imports it, so a project no longer needs an extract of its own;
  the GUI's settings offer it as **Fetch OSM data** while the project lists no extract, an answer that the server
  marks as incomplete is refused instead of written, and a second fetch replaces the extract and reads the copy
  again.
- `naves landcover fetch` downloads the ESA WorldCover tiles that the map's area needs into the project's
  `landcover` folder and lists them in `sources.land_cover`, so the ground data no longer has to be fetched with
  `curl`; the tiles are the ones of the map plus the margin the reader needs, a tile that is already in the folder is
  not downloaded again, and an answer that is not a GeoTIFF is refused instead of written.
- The corner of the map top right holds the ways back to a whole view: a compass rose of five buttons in the 3D view
  (from the four sides and from above; the one used last stays outlined until the camera moves) and, on the map, one
  button that shows the whole map.
- `NAVES_SANDBOX_BASE` sets the folder the sandboxes of `binarize.exe` and of `naves navmesh` are created in
  and deleted from (`/var/tmp` on Linux by default), so they can go to another disk; a failed `naves navmesh`
  run keeps its sandbox there.
- `naves navmesh` builds the navigation mesh of a project: it starts `DayZDiag_x64.exe` as a navmesh data
  server, takes the geometry from it and builds the mesh with the generator inside Náves (`dayzmake-core`), so
  no external navmesh tool is needed; `--server` uses a data server you started yourself, `--capture` replays a
  `.dzgeo` recording, and a run that cannot build every tile writes `<world>.partial.nm` and leaves the old mesh
  alone. `Ctrl-C` stops `DayZDiag` and removes the mod link and the sandbox; a run that fails after `DayZDiag`
  started keeps its sandbox and names it, for the logs (`diag.log`, `profiles/`).
- The 3D view shows the terrain the game gets (the ground the roads shaped) and previews a terrain brush stroke while you drag it; after a stroke the roads are fitted to the new terrain again in the background. The road shaping stays in the view while the roads are fitted again. The window repaints while a preview or a refit runs, so their results show without a mouse move.
- A 3D view of the map: Ctrl+Tab, with the mouse and keys of Workbench. The terrain is draped with the base map and the layers and lit by a noon sun; the tools work on the ground under the pointer; the editing overlay, the selection and the problem markers are drawn on the ground in 3D.
- Groups in the item list fold and show how many items they hold; a group of road pieces can be narrowed to straights, curves or ends.
- MCP tools for terrain edits, placed models, object edits, bridge replacements and a catalog search, each reading the
  edit files again before it writes, so an edit the editor or you made meanwhile is kept instead of overwritten.
- The Objects level: place any catalog model, move, turn, scale, duplicate and delete it. A model's outline, the click
  that picks it and the pad the build levels under it keep the size the game's model has, also on a map whose
  horizontal scale is not 1.
- Generated objects can be moved, deleted and replaced on the Objects level; a bridge is replaced
  as a whole from the Roads level (Alt+click). A generated object you took away keeps its dashed outline on the map,
  also after the roads were built again and it is no longer generated.
- Agents get a guide to the editor, its data and its tools (the MCP tool `guide`): a line for every tool of
  the MCP server, the terrain and object ones included, the ids the tools take and the edit file each change is
  written to.
- The chat's header lets you choose the agent's model, thinking level and its other settings; they are remembered
  per agent.
- An agent's entry in `settings.toml` keeps what you chose for its settings and the models it offered last time:
  its next session opens with the choices it still offers, and the picker of the chat can name the models of an
  agent that is not running.
- Settings → Agent sets up the agents the chat starts: one row per agent with **Use**, **Test**, **Change** and
  **Remove**, and **Add** with the presets of Claude Agent, Codex, Gemini CLI, Mistral Vibe and OpenCode (the
  installed ones first) or any other program. A row with arguments is edited one argument at a time, **Test** starts
  the agent, asks it who it is and ends it again, and nothing is saved while a row does not pass: the row says
  which field to fix instead.
- The chat panel of the editor: **Ctrl+E**, the palette or the **Agent** toggle at the right end of the dock opens
  it, on either side of the window and as wide as you drag it (320 px to half the window); in a narrow window it
  shares the place of the panel on its side, with two tabs, so that the map keeps 360 px. Open or closed, the side
  and the width are kept in `settings.toml`.
- You talk to the agent in the chat panel: Enter sends what you wrote and Shift+Enter begins a new line, **Send**
  turns into **Stop** while a turn runs (Enter then sends nothing), and Esc gives the keyboard back to the map
  without stopping the turn. A question or a login the agent waits for is pinned above the field with its options as
  buttons, the first one focused; Ctrl+E closes the panel while the cursor is in the field; the header's agent name
  is a menu while more than one agent is set up, and **Start again** starts a stopped agent with the end of what it
  printed in the chat.
- The chat panel shows the conversation: your messages and the agent's, the agent's thoughts and its tool calls
  (a click unfolds the text, a picture or a change to a file), the plan of the running turn at the top, and one row
  per change the agent made to the map with **Go to** and, while it is the newest edit, **Undo**; pointing at such a
  row draws its place on the map as a dashed outline. **New chat** in the header begins a conversation over.
- Place names from OpenStreetMap on the in-game map: named cities, towns, villages, hamlets, farms and localities
  of the project's copy become the world config's location names.
- `naves osm import` keeps a copy of the OpenStreetMap data of the map's area in the project; builds read only that
  copy (run it once for existing projects; `--refresh` reads the extracts again and replaces the copy). The build stops, naming the command, when there is no copy or the map's
  area left it; `osm_source_changed` and `osm_sources_changed` (information) tell that the extracts changed since the
  import. `build/report.json` gets `osm` with the features per kind (count, length, area) and the imports, and the
  mod's credits name the date of the OpenStreetMap data.
- MCP tools `osm_import`, `osm_kinds` and `osm_features` import the OpenStreetMap data into the project's copy, count
  its features per kind and list the features of a kind in a rectangle, 200 to a page. `validation_list` no longer
  names the two build-only rules.
- `naves osm import` prints a progress line to standard error for every pass over the extracts, and the editor's
  log shows them; it warns when the extracts do not cover the whole map area or when `sources.osm` lists other
  extracts than the copy was made from; a refresh also lists moved nodes whose OpenStreetMap position changed. Only one
  import of a project runs at a time (`osm/.import.lock`), and readers wait a moment for a copy that is being written.
- A map whose OpenStreetMap copy is missing, does not cover the map or is damaged is still drawn in the editor, without
  the ground that OpenStreetMap gives, under a banner with the **Import OSM data** button; an import reads only the
  ground, the roads and the road data again, and nothing when it had nothing to do.
- **Import OSM data** in the project settings (and in the build panel when a build says the copy is missing) imports
  in the background; **Refresh…** replaces the copy after a question.
- Earthwork shapes can be selected, changed, moved and deleted; a road's properties can switch its earthwork off.
- Terrain brushes: raise, lower, smooth and flatten, each stroke saved in `edits/terrain.toml` as ground or finish. `,` `.` and Ctrl with them (or Alt and Ctrl with the wheel) change radius and strength; the status line has a Ground | Finish switch and shows the brush ring; the Map tab of the settings holds the brush defaults.
- Earthwork on every level: pick a shape (pad, cut, fill, mound, pit, ramp, ditch, embankment, terrace step) in the item list and draw it with Area or Line; Shift+V picks the last shape again and Shift+R on the Terrain level the ramp. Every level now shows the item list with its own panel under it.
- `naves:earthwork=no` on a way switches the earthwork of that road off; the earthwork keeps ground shaped by hand and reports a `road_conflict` where a road wants another height there.
- Builds apply `edits/terrain.toml`: ground edits before the roads (roads do not change their shapes), finish edits after them; the report counts them.
- `edits/terrain.toml`: brush strokes and earthwork shapes, in latitude and longitude and real metres.
- `edits/objects.toml`: placed models, edits of generated objects and bridge replacements, in latitude and longitude.
- Builds place the models of `edits/objects.toml` and replace whole bridges by a model scaled to the span; the report
  counts the models, the replaced bridges, the object edits it applied and the entries it kept in the file. A bridge
  span ends where its stretch ends, so of two bridges that follow each other in the road network a replacement takes
  only the bridge it was made for.
- Placed road pieces and replaced bridges get the ground shaped to them (switch off with `earthwork = "none"`).
- The editor serves its MCP server to local MCP clients (Settings → Agent): they see what the editor shows, move the view and edit roads, undoable with Ctrl+Z.
- Settings → Agent adds Náves to the settings of Claude Code, Codex, Gemini CLI, Mistral Vibe or OpenCode with one
  click, which is for the agents you start yourself, outside the chat.
- The editor can start an ACP agent in the project folder and hand it its MCP server; the chat panel is where you
  talk to it.
- `naves mcp --attach` connects an MCP client to a running editor, and finds it by itself (`--project` picks one of
  several): the client entry never changes and holds no password, and "Copy connection" copies it.
- MCP in the editor: `view_get` tells what the editor shows (view, level, base map, layers, tool, selection, pointer) and `view_go` moves the view.
- `naves mcp` tells its clients how its coordinates, ids and edits work.
- `naves mcp` lists the roads of a part of the map (`roads_list`).
- `naves mcp` can add, change, delete and reset roads (`road_add`, `road_modify`, `road_delete`, `road_reset`); ways
  that are not roads (streams, rivers) are refused, and moving a junction point does not move the other roads there.
- The Roads level lists the road classes and the game's road pieces (one group for each road family), junctions and
  bridges; in the Everything scope the road classes stay on top. The tools in the rail are readable on the dark chrome.
- The item list can show what fits the level or everything; an item of another level can be used without leaving the
  level.
- On the Roads level the roads as read from OpenStreetMap and your edits are drawn over the map; a click selects a
  road or a node of it.
- Edits made in the GUI are saved at once to `edits/ways.toml`; Ctrl+Z and Ctrl+Shift+Z undo and redo them, Ctrl+R
  rebuilds. A project without OpenStreetMap files shows the roads of its edits.
- On the Roads level roads can be drawn (C), moved (G), cut (R), joined (T), made a bridge (Shift+T) and deleted (X).
  Cut, Join and Bridge also work on a node where roads meet.
  The node tools show the nodes of the road under the pointer.
  A right click or a double click finishes a line. Space no longer pans the map; it finishes a line.
- The properties of a road can be changed in the GUI — class, surface, bridge, layer, keep as drawn, let road planning
  route it — and an edited OpenStreetMap road can be reset. A road with a moved node counts as edited (blue, with
  ticks, and it can be reset).
- The GUI is dark by default, with a colour-blind safe palette (slate panels, the active tool in the accent colour, checkboxes and radio buttons with a visible box); light and the system theme are in Settings, Map.
- `naves dem fetch` downloads a bare-earth height model from Mapterhorn for the area of the project (2.5 m pixels by
  default, `--zoom`, `--pixel-m`), caches the tiles in `dem/mapterhorn/`, writes `dem/mapterhorn_dtm.tif` with an
  attribution sidecar and lists the file first in `sources.dem`. Where Mapterhorn has nothing finer than Copernicus
  GLO-30 it refuses and leaves the project alone; `--force` fetches the 30 m fallback. The advice printed by
  `naves new` names the command.
- Road planning re-routes curves tighter than the road pieces. A zone of tight road (plus two minimum radii of road
  on each side) is re-routed inside a curve the pieces can build, **not steeper than the road as drawn or its type's
  aim** (or, where a route needs more, at a raised limit up to the type's ceiling, reported), not further than three
  minimum radii from the drawn line, crossing a stream only as often as the drawn line
  does and keeping out of another road's earthwork; junctions, dead ends, deck ends and the cut of a closed loop stay
  where they are. It is **switched off in this release** (`REROUTE_ENABLED`), so nothing moves and `roads.planning` in
  `build/report.json` is `{"enabled": false}`. With it on, roads inside planned curves move by up to three minimum
  radii (about 30 m), so edits that are keyed by slot can be orphaned (`orphaned_edit`). With it on: new findings
  `road_curve_planned` and `road_curve_not_planned`, `roads.planning` in `build/report.json` with the totals and every
  zone, a line in the build summary and a progress line with the time of the stage; the `road-analysis` example runs
  the stage with `STAGES=plan` (and `plan+smooth` together with the smoothing).
- Hand-made road edits in `edits/ways.toml`: nodes and ways in latitude and longitude, OpenStreetMap style (add, modify,
  delete; ids `u<n>` for what you drew). The build applies them to the OpenStreetMap roads, or builds a map without
  OpenStreetMap files from them alone; edits always win and a drawn way is kept as drawn (`naves:keep`; road planning re-routes it only with `naves:plan=yes`).
  New findings `edit_broken`, `edit_original_changed` and `edit_outside_map`, an `edits` section in
  `build/report.json`, and a line in the build summary and the MCP `build` result.
- Lots take hand-made edits: a closed way in `edits/ways.toml` with lot tags (`amenity=parking`, `tourism=camp_site`,
  ...) adds a lot, replaces the outline of the OpenStreetMap lot of that id or, with `delete`, removes it, also on a map
  without OpenStreetMap files; the lot stage never removes or cuts a way tagged `naves:keep=yes`.
- Lots — car parks, camp sites, caravan sites, rest areas and coach parks — get a full paved or grass surface and
  smooth ground; the roads inside them are no longer built, and their access roads end just inside them (an access road keeps at least 15 m, so that one that leaves a T beside the lot is still
  laid). **The lot stage is now on**
  (`LOTS_ENABLED`); a paved lot is painted with the soil surface (the game
  ignores the mask alpha that would select a fifth, tarmac layer, so there is no tarmac ground; the generator still
  knows the layer, `TARMAC_PAINTED`). Switching it on is a **breaking** change for user edits: edits on removed or cut
  roads are orphaned (`orphaned_edit`); on the example about 85 roads are removed and 21 cut. New findings
  `lot_smoothed`, `lot_surface_only`, `lot_excluded`, `lot_steep`, `lot_move_limited` and `road_in_lot_dropped`, a
  `roads.lots` section in `build/report.json`, a line in the build summary and a progress line with the time of the
  stage.
- A road line marked `naves:keep=yes` is kept as drawn by the network clean-up and the smoothing: it is never removed as a
  sidepath, stub or speck, no junction merge moves its nodes, no bridge approach cuts or moves it, and the smoothing leaves
  its points alone. A removal or move that would have to change it does not happen and is reported with the reason `held`.
- A stage that smooths road lines before bridges are fitted is in the code and switched off in this release
  (`SMOOTH_ENABLED`; the road planning is built first, then it is decided whether the stage is still needed), so nothing
  moves and no edits are orphaned by it. Properties of the stage when it is on: each chain of stretches that merely continue each
  other is fitted by a smooth curve within 2 m of its OpenStreetMap line, with junctions, dead ends and bridge ends
  fixed, and a curve tighter than the tightest curve piece of its road type is widened outward to that radius
  (an open corner may be cut inward). Roads then move by up to 2 m, and inside a widened curve by up to two minimum radii (about 20 m), so edits that are keyed by slot can
  be orphaned (`orphaned_edit`). With it on: new findings `road_curve_widened` and `road_curve_too_tight`, a `roads.smoothing`
  section in `build/report.json`, a line in the build summary and a progress line with the time of the stage; off,
  `roads.smoothing` is `{"enabled": false}`.
  A curve that cannot be widened goes back to the line as drawn, keeping the vertices OpenStreetMap drew (not a
  resampling at 2 m that could drop one and turn the first segment by several degrees; blended over 6 m at its ends),
  a widened line does not enter water (`blocked_by_water`), curves within 25 m of a bridge end are not widened, and
  points within 0.20 m of the line through their neighbours are dropped after the stage (the placement walks fewer
  points). The tight length of the report is measured the same way before and after: on samples of about 2 m, also
  where a curve went back to the line as drawn with widely spaced vertices (a sharp corner no longer stops counting as
  tight).
- **Breaking:** the clean-up of the road graph removes and cuts road stretches (sidepaths, stubs, merged junctions,
  collapsed small roundabouts, the cut-off end of a deck; cut pieces are `<id>/side<n>` and `<id>/approach<n>`), so an
  edit on a stretch that went is orphaned, and an edit keyed by slot can lose its object where a stretch was cut or its
  end moved. Both are reported as `orphaned_edit`.
- A junction on the end of a bridge deck is moved off it (the clean-up of the graph, before bridges are fitted). Where
  the bridge's road goes on, the roads that met the deck end are joined to it 8 m further along (a new node; the
  first 8 m are the stretch `<id>/approach<n>`); where it ends in a T, the last 8 m of the bridge become an ordinary
  stretch (only if the bridge stays 24 m long, no other deck, tunnel or loop ends at that junction and no road passes
  under the cut-off part). What was done is
  `bridge_approach_made`; a place that could not be changed is `bridge_end_at_junction` with the reason `no_room`,
  `bridge_too_short` or `road_below`.
- Sidepaths are cleaned up before bridges are fitted. A road or track of a lower family that runs within 15 m beside a
  road of a higher family, on one side and along it, for at least 30 m (any length beside a road tagged
  `foot=use_sidepath`), is not placed where it disturbs: where the two earthworks (half the width and the shoulder
  ring of one and a half terrain cells each) overlap or leave less than a cell, or along a bridge of the road
  (`road_sidepath_dropped`). Roads that met the removed part end on the road instead, by a straight connector (the
  road within 15 m of the joint, the connector to where the joint moved on the road at most 30 m, never across a
  third road, also after it moved onto another new junction); a run that would need a connector across a third road, or whose removal would split the network, stays
  and is listed by the `road-analysis` example. Footways and paths are not touched. Stretch ids are kept; pieces of
  a cut stretch are named `<id>/side<n>`. A removal never cuts a connected piece of the road network off from the
  rest; a run is the whole part within 15 m of the road, also where the track bends to join it; roads that met it go on
  along their own direction to the road, the rest of a track merges at a shallow angle, and joints use a node of the
  road within 12.5 m (a junction piece), keep new nodes 12.5 m apart and keep 12.5 m off the end of a bridge (a road piece shorter than 25 m between two
  bridges or tunnels is not joined). A road that merely ends at a removed track is joined to the
  road, a junction approach with a short parallel tail is not a sidepath (the 30 m must be met along the road), and a
  refused split is reported as `would_split`. A joint is never made onto the end node of the run's own stretch that the
  run does not reach (the lower leg of a switchback stays, reported as `loops_back`), and a dead-end side street goes
  whole instead of leaving a short rest joined to the road.
- The roads that are drawn twice are dropped before a clean-up of the road graph, whose four steps (sidepaths, short
  dead ends, close junctions, bridge approaches) are the next entries. Their findings (`road_sidepath_dropped`,
  `road_stub_dropped`, `road_junctions_merged`, `bridge_approach_made` as information, `bridge_end_at_junction` as a
  warning) are also in the MCP rule list. The tag `foot` is read from OpenStreetMap (`foot=use_sidepath` on a road).
- Short dead ends and junctions too close to tell apart are cleaned up before bridges are fitted. A dead-end stretch
  shorter than 6 m that is not drivable, or drivable and shorter than its own width, is not placed
  (`road_stub_dropped`); points of a road closer than 0.5 m to the point before are merged. Junctions joined by a
  stretch shorter than 6 m become one junction on the node whose roads rank highest, or on the end of a bridge or
  tunnel (`road_junctions_merged`); the roads that met there end at the merged junction. Groups that cannot be merged
  (a roundabout, two bridge ends, wider than 12 m, a straightened road that would cross another) are left as they
  are and reported (`road_junctions_not_merged`, information). A road cut at the edge of the map is never a dead
  end; a junction next to the end of a bridge counts as that end. Stretch ids of roads whose end moved are kept (edits
  keyed by them survive); an edit on a stretch that went is orphaned. The `road-analysis` example lists every point that was
  merged away, the components after each step and the drivable length.

### Security

- The `serde_json` crate is raised from 1.0.154 to 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650).
- The `url` crate is raised from 2.5.8 to 2.5.9 (RUSTSEC-2026-0592).

### Fixed

- An `osm/.import.lock` left by an import that was stopped (Ctrl-C) is taken over at once on Linux (its process is
  gone), not only after an hour; a project without OSM extracts no longer gets an empty `osm/` folder from an import.
- The editor no longer overwrites changes made to the edit files outside Náves; it reads them again.
- An edit of the roads and the terrain together (deleting a road and the shapes attached to it) is one undo step; if the second file cannot be saved the first is put back.
- Enter in a text field no longer finishes a line. Without elevation files the Roads level says so. The road
  properties can be read by screen readers. The layer checkboxes are readable in the dark theme. The OpenStreetMap
  extract is read once per reload instead of twice.
- In Everything the road classes stay widest first; the sizes are no longer hidden by the scroll bar.
- Join no longer drops the end of the second road when the two ends are apart. Bridge and Join on a junction take the
  road under the pointer. Nodes of deleted or changed roads that no road uses any more are removed from
  `edits/ways.toml`.
- `roads_stats`, `validation_list` and the road layers of `render_topdown` in `naves mcp` follow changes of
  `edits/ways.toml`.
- A lot entry holds the access road's end and only those joints inward that lie over the lot and within the entry's
  reach (its patch plus 1.5 terrain cells), to the lot's height there. A joint outside the lot, or farther in than
  that, is not held to the lot: the solve places it as it places any road joint, its target the ground there (or the
  lot's surface where it lies over the lot) within the grade limits of its road type. Before, the inwards hold reached
  by distance only, so it also held a joint outside the lot to the lot's steep surface, which pinned the road there
  to the lot's grade (53 % on the steep car park of the example, and three of its `road_grade` findings).
- An access road whose remainder behind the lot cut the placement drops (shorter than half a road piece is wide, or
  ending under other roads) is reported: the build counts it as a lost entry (`1 entry lost` in the lot line and
  `entries_lost` in `roads.lots`) and `road_in_lot_dropped` names it, instead of the lot silently losing the access
  road.
- The `LOT_ENTRY` figure of the `road-analysis` example measures the step where the game shows it: the height of the
  joint the lot entry holds (the end of the access road, on its cap's end) against the lot's surface at that same
  joint, not against the surface at the entry junction 4 to 6 m away. On the example the figures fall from up to
  3.28 m to at most 0.10 m, which is the step that is really there. The height is read off the built road at that
  joint, not the height the hold asks for, so a solve or a strip that stops honouring the hold shows as a step.
- A road part that cannot be placed no longer takes the rest of its road with it: the next part of the placement unit
  starts from where the line is (not from the stale pose where the failed part ended), so a miss stays one `road_gap`
  and the junctions and parts behind it are placed. A part with a free end that gets no pieces is now a `road_gap`
  finding too (it was silent), unless it is shorter than the shortest piece.
- The ground under a bridge reads the stretches' ends from the road graph, not from the node numbers in their ids
  (the numbers are stale once a clean-up moved an end), and leaves map-edge nodes out as its comment says.

### Changed

- The default shortcuts are on the left half of the keyboard, so the right hand stays on the mouse. WASD pans, Q and
  E zoom, Shift and Ctrl make it faster and slower. Select is Esc, Move is G, Line is C, Area is V, Delete is X.
  The digits 7, 8, 9 and 0 are also Alt+1 to Alt+4. Shortcuts you changed in the settings stay.
- Road placement is faster at equal input: a block-wise nearest-point lookup gives bit for bit the same result
  (road placement on the Berchtesgaden example at terrain size 2048 went from about 729 s to about 550 s).
- A roundabout with a radius below 10 m on the map (about 20 m in reality) is a plain crossing, whatever the road
  pieces allow; before, only a ring tighter than the tightest arc of its surface was. Each collapsed roundabout is a
  new finding, `road_roundabout_collapsed`, at its centre.
- A short ramp instead of a step next to junctions and bridge ends, where the geometry allows one. Where a road has to
  change height over a short length next to a junction or the end of a bridge deck, the height solve gives it a ramp
  inside its family's grade ceiling instead of a step. A road that passes through the patch of a junction it belongs
  to without a joint of its own there gets a joint where it enters the patch and one where it leaves it (where one
  would lie within 4 m of a joint the road has, that joint is held instead, unless it is a bridge deck's or the start
  of the chain; the junction's plane holds them, so the road lies on it inside the patch), instead of being held at a
  joint further away or by a pin on the line to the next joint. Within 25 m (along the road) of a joint a junction
  holds, of one added at a patch or of the end of a bridge deck the grade may change by up to 10 % at one joint, or by
  what the family's vertical radius allows over the run where that is more; a change of grade over 20 % costs as much
  as a hold that is given up. The rules outside that zone do not change (the heights of roads near it do, as the
  solve is one calculation). Next to a junction or a deck end the order of what gives way is: the grade ceiling (firmer
  than before inside the zone), the junction's hold and the deck's join, the grade break, the ground. A break over
  10 % that was needed to keep a hold is reported by `road_grade` as "The grade changes by 14 % at one point, the most
  a vehicle takes there is 10 %". The 10 %, the 20 % and the 25 m are estimates, not yet driven in the game. Three
  vertical bends of 5 to 6 % are no longer reported by `road_grade` because the zone limit now covers them (their
  heights are the same as before). A deck whose end faces a junction whose patch starts within 4 m of it (no joint fits
  between them) is tied to that junction's plane where the road enters the patch, even if the junction already holds
  another joint of the road: the junction or the deck gives way before a step is left (being off its ground costs a
  junction far less than a step), and `bridge_end_step` measures the step there too (it measured at the closest approach to the
  junction's centre before, which hid a step at the patch's edge). On the example (terrain size 2048): 186 joints added;
  `road_misses_terrain` 4285 to 4175, `road_conflict` 899 to 845, `road_not_drivable` 185 to 182; `road_grade` 4 to 11
  (ten of the new wording, at breaks of 11 to 18 %), `bridge_buried` 6 to 8 (two new ones of 0.2 m each, ground a road
  next to the deck holds) and `bridge_end_step` 3, as before: at 74208396 and 39605281 the deck and the junction at its end now
  meet (at the first the deck rose 0.27 m and the junction's plane fell 0.51 m, the junction at the deck's other end is
  0.79 m above its ground), what remains of 74208396 is a step of 0.6 m against the next junction, 22 m on.

### Fixed

- A short bridge over a road that cannot be built is reported. A bridge of at most 3 m over a road is a grid of panels so
  that the road below passes; in an install without the concrete panels it became plain road without a word, a wall
  across the road below. It now gives the finding `bridge_not_built`, as a longer bridge does.
- A road is held to a junction it crosses without a joint. The height solve held a road to a junction only at a joint of
  its strip that lies in the junction's patch (or at the nearest free joint of a piece within 13 m); a strip that runs
  through the patch between a bridge deck and a joint that is held to another junction or is the deck, with no joint of
  its own there, was held to nothing, so it stayed on the ground while the junction's plane stood above it (240795460 at
  Berchtesgaden: a 2.4 m break and a 2.5 m `road_conflict` at its junction, 6.2 m from the deck end, patch 5.0 m). The
  junction's plane now holds the strip's interpolated height where it runs nearest the junction inside the patch, by a
  row that costs as much as a bend over its limit. It applies to a run of road between a bridge deck and the next
  joint; a plain road is held by the rules it had. Where keeping the plane would cost more in vertical bends next to the level deck than the break, the solve gives the
  hold up (74208396 stays 0.76 m under its junction; the grades there would stay under their ceiling), and the break is the finding
  `bridge_end_step`, which now compares the road with every junction of the bridge's roads within 25 m of the patch
  that the road runs through, not only those within 4 m of it. A junction in the patch of a deck's end is left to the
  rules of the deck. On the example `road_not_drivable` has a new finding at (5599.3, 7126.6) (1 % over 4 m, 20 %
  across, 100 m from the junction; the heights around it moved by 0.1 to 0.2 m) in place of the one at (5700.7, 7083.7).

### Changed

- The messages of two bridge findings are exact. `bridge_end_step` for a road that runs through a junction's patch beyond a
  deck now reads "The road beyond the deck of bridge N is 0.8 m below the plane of the junction at (x, y) where it enters
  its patch" (the number was the road against the plane, not the deck's end), and `bridge_buried` says "1 place" for one
  place.

- A bridge deck is held to the junction at its end, and a step there is reported. A run of bridge pieces is one level
  deck with one height, which the height solve held to a junction from the deck's middle: a deck whose middle lay more
  than about 10 m from the junction at its end (a 25 m metal bridge, a 10 m panel grid ending 5.4 m from an overlay) was
  not held at all, the roads on the two sides of the joint got different heights (1.5 m at Bergwerkstrasse) and the
  ground over the deck stood in the lane. Now the junction rules (the patch, the end of a chain, a meeting with an
  earlier road, and the lean of the junction's plane) measure from the end of the deck that faces the junction, and a
  chain that starts at the end of another chain's deck takes the deck's height. The shoulder ring of any road (the bridge's own included)
  inside a deck's end guard and width takes at most the deck's surface (it held the ground over the deck before; the road's
  core is as it was). A deck with a junction at each end that want different heights keeps a step at one of them, and
  that is the new finding `bridge_end_step` (the deck and the junction or road it joins differ by more than 0.5 m; also in
  the MCP rule list). On the Berchtesgaden example at `terrain_size = 2048`: `bridge_buried` 20 to 6 (the four sites of the
  game check: three are free of ground, 48450084 keeps 0.81 m from a wide road that leaves the end node at an acute angle),
  `bridge_end_step` 3 (0.5, 0.6 and 0.8 m, not reported before; 2.4 m at 240795460 is gone with the junction hold above; a deck end is compared with the junction the solve holds it to and, for a deck inside a chain, with the junction's plane where the road runs through its patch), `road_conflict` 905 to 899, `road_not_drivable` 186 to 185 and
  `road_misses_terrain` 4292 to 4285. **Worse:** Silbergstraße (1341010238) has 0.27 m of ground in its deck (0.14 m before), road pieces missing the terrain by more than 2 m are 156 (150 before), and `bridge_clearance` 0 to 1 and `road_grade` 3 to 4 are both at bridge 299428041,
  whose road below starts at the bridge's end node: it had an unreported 5.7 m step and now starts at the deck's
  height and keeps 2.3 m of the 4.5 m clearance, with a sharp crest. The deck stays level; pitched decks are not part of this.
- Bridges, as measured on the Berchtesgaden example at `terrain_size = 2048` (`docs/research/2026-11-18-bridges.md`):
  79 of 84 OpenStreetMap bridges are built from a part (a bridge of at most 3 m is plain road on purpose; 65 were built
  before), 6 bridges have ground in their deck (`bridge_buried`, 64 spans before; 20 before a deck was held from its end), 3 solid parts stand on a road
  below (`bridge_blocks_road`, 8 before), four of the six bridges over roads are measured and keep 4.5 m, one (299428041) reaches 2.3 m (Silbergstraße, way 1341010238, is
  not measured, so its clearance is not shown), and the road findings are `road_misses_terrain` 4285 (14 more than
  before the ground work, 4271; the baseline is 4317), `road_conflict` 899 (the baseline is 900) and
  `road_not_drivable` 185 (the baseline is 189); `road_grade` is 4 and `bridge_clearance` 1, both one worse than before
  (see the next entry).
- **Breaking:** the ground under a bridge is shaped for the bridge, not left alone. Under every placed part of a bridge (a model between its ports, a step of a panel grid, from the placed deck and its height: a grid lengthened over a road, a model slid or grown, a grid that follows a bend) the terrain is cut to a ceiling of the deck's height less what hangs under it (the catalog's slices of 1 m) less `BRIDGE_AIR_M` = 1 m; the cut spreads sideways with the cutting slopes across the width of what is below the deck plus one and a half cells, so that the opening is open at both sides. Under what stands (end blocks, arch flanks, posts, the cross walls of `bridge_concrete3`) the cut is the same and never goes to the foot: the foot is only the lowest that another road's cutting may take the ground to, and nothing beside the deck has one. Where an end holds nothing back the ceiling rises to the road's height at the port. Within the end guard of a free end (a cell along the deck, `cell * (|ax| + |ay|)` for a deck turned against the grid; the whole of a deck shorter than two guards) the ground is under the deck but not cut for it, so that a terrain cell that straddles the port line does not slope the road's last piece down; beyond the guard ground under a deck is never raised, inside it the bridge's own road may hold or raise it up to its road height (the abutment's fill). The road a bridge is part of, up to the next junction at each end, holds nothing under its deck beyond the guard; a road above the underside of the deck claims a vertex under it beyond the guard only within its own width, not with its shoulder ring (inside the guard and the deck's width a shoulder ring of any road, the bridge's own included, takes at most the deck's surface); inside the guard, ground above the deck's surface within the deck's width is cut down to the surface (never below it) unless another road's core holds it; a road below keeps its core and the ground around it, and the core of another road is never changed. New findings `bridge_buried` (ground in the deck: more than 0.1 m above the underside of the deck beyond the guard, above its surface inside it, with the road or patch that holds it or "no road"; the message names the reference) and `bridge_post_floats` (a post, pier or wall foot more than 0.5 m above the shaped ground) in `validation_list`; a `road_conflict` that the cut under a deck causes says so. `conform_bridges` and `bridgeground::bridge_spans` in the library, `Conformed` has `buried` and `floating`. A step of a lengthened panel grid now starts where its placed panel does, not at the end of the junction piece the grid lies over (the first step used to fold back and leave the deck's end without a span). The old rule that left the ground under a span alone is gone.
- A bridge over a road is placed so that the road passes through its opening. For every road below a bridge (a crossing of the two lines; hits within the deck's and the road's half widths of a shared node are none, a road that leaves the node, loops and crosses further on is found there) the part carries the road's footprint (`width / sin(angle)`, the sine at least 0.01), a metre of margin, the skew of its centre line across the part and, for panels and plain decks, the run of the cutting's walls; 4.5 m at the centre line and 3 m over the footprint, and nothing that stands (end blocks, arch flanks, posts, the cross walls of `bridge_concrete3`) passes a road. The first that works is used: the part the table gives, slid along the bridge's line within its straight room (and the turn limit and the posts); the panel grid, lengthened into the road beside the bridge by exactly what each end lacks (a grid over a road below grows by at most 15 m at an end and as far as that road goes on, keeping a metre before a junction, another bridge, a tunnel or a dead end; an end where the road's footprint would still be outside the deck does not grow; a bridge of 3 m or less over a road is such a grid; it needs no straight room and follows the road's bend; a grid not over a road never grows; `bridge_concrete3` over a road becomes a panel grid); else the placement with the least missing and the new finding `bridge_blocks_road` (also in the MCP rule list) with the missing metres. `report.json` has `slid_m` and `below` per bridge. The clearance of the height solve keeps 4.5 m under the deck's deepest point over the road's centre line and 3 m over its footprint, not the deck's thickness over its longest opening. `bridge_blocks_road` is reported where a placed piece of the road below (or of a part split from it) runs under the placed deck; `report.json` says `placed` per road. New module `bridgefit`; `over_crossings` gives the angle.

- A bridge gets a straight lead on its own axis, and a missed heading is reported. Where the road beyond a bridge's end leaves it turned away from the deck, its last stretch before the bridge is made straight on the deck's axis (`2 R tan(turn/2)` metres, at least 4 m, R the tightest curve of the road's pieces), so that the road joins the deck instead of leaving a kink or a gap (the fit to a grid turned by 66 degrees gave up with a 37 m gap on the Berchtesgaden example); nothing is moved at a junction, at a node of bridges or where the road is too short. The steps of a bent grid run chord to chord on the heading of their chord. Where no lead is possible the road is fitted to the grid's start on its own heading, so that it closes in position, and the heading that is left is the new finding `road_kink` (more than 5 degrees off the deck's heading, reported only at the ends of bridges, with the angle and the site); `road_gap` and the moving of junctions count positions only, as before. A road leaves its OpenStreetMap line by up to the lead's length near a bridge (up to 12 m on the Berchtesgaden example). `build/report.json` says per bridge what was done at each end (`lead`) and where a short model lies (`part_start_m`).
- Panel grids and the short bridge models are laid. A bridge built from concrete panels is a real bridge: `count` panels along its own line, from its start to its end, each on the line's heading at its centre (a grid follows a bend), `abreast` side by side centred on the line, all scaled alike, crosswise (yaw is the heading plus 90 degrees) with the origin 0.12 m times the scale below the deck level (measured in the game). The grid is one level deck for the height solve, as thick as a panel at its scale, with no road under it; the two bridges that were plain road in the interim (Silbergstraße and the bridge at 2347, 6546 on the Berchtesgaden example) are bridges again. Panels are the only scaled objects of a bridge. A model lies from the start of its stretch whichever way a road is walked, a model shorter than its bridge is centred on it (it keeps to the end where another bridge meets it, so that decks of bridges that meet end exactly at their node). The Sakhal archive (`bridge_wood2`, `bridge_concrete3`) is unpacked for `binarize` when the map uses its models; a missing archive stops the build and names the model. A model shorter than its bridge lies in one place for the post check, the report (`part_start_m`) and the placement: centred, or reaching the node where other bridges meet it (between two such nodes it is not used and the bridge is a panel grid). A panel grid joins the road before and after it: the approach is fitted to the grid's first step (position and heading) and the road after it starts on the last step's heading; a corner the pieces cannot close is a `road_gap`. `build/report.json` has a `bridges` list and the build prints one line per OpenStreetMap bridge: what it was built from (fill, panels n x k at scale s, model x count) and why.
- An OpenStreetMap bridge is built from the part that fits its length, and only a model grows, only along a straight line. At most 3 m it is plain road on the terrain (unless it meets other bridges at a fork of bridges); from two thirds of the length of a bridge model of its road it gets the shortest such model that covers it (a chain of the longest for a longer bridge; `bridge_wood2` alone, never chained; `bridge_wood_25` only where the ground under each of its posts is within their reach); every other bridge is a grid of concrete panels that covers it exactly: panels along the bridge and side by side, all scaled alike (0.75 to 3) so that they make the bridge's length and come as near the road's width as they can. A model longer than the bridge grows into the road at both ends only where the bridge and that road turn by at most 5 degrees together and 1 m stays before a junction, another bridge or a dead end; otherwise the bridge is a panel grid. Bridge ways that follow each other are one bridge, with the id of the lower outer way (edits of the other ways no longer find their objects). No bridge is dropped, and the build keeps for every bridge what it became, why, and why its room ends at each end; the warning `bridge on <id>: no room for a bridge model between the junctions` is gone. Before, every bridge grew to its family's longest model around any bend (on the Berchtesgaden example a 3.9 m bridge became a 37 m deck with an end 13 m inside a hillside) and 19 of 84 were dropped. A bridge over a dip now keeps 1 m from the end of its stretch where the road beyond turns at once (more than 5 degrees) or is another bridge, and an OpenStreetMap bridge built from its own part gets no bridge over a dip. The new finding `bridge_not_built` reports an OpenStreetMap bridge laid as plain road because the install has no panels and no bridge model that fits it.
- Bridges are never scaled. A road gets the bridge models of its family (asphalt 1 and streets `bridge_metal_25`, asphalt 2 `bridge_stone_25`, asphalt 3 `bridge_stone_25` or `bridge_concrete3`, gravel and dirt tracks `bridge_wood_25` or `bridge_wood2`) that are at most 1 m narrower than its piece; wider is always fine. Which of them a bridge gets goes by its length (see below); a bridge over a dip gets the longest, at its own size.
- The road catalog also reads the concrete panels (`panel_concrete_1`, `_2`) from `addons/structures_roads.pbo`, `bridge_wood2` and `bridge_concrete3` from `sakhal/addons/structures_sakhal.pbo` and the concrete pipe from `addons/structures_industrial.pbo`, and measures per bridge model, on the faces of its Geometry LOD, what is below the deck in slices of 1 m: what hangs (the deck, the intrados of the stone arch) and what stands on the ground (the metal bridge's end blocks, the arch's abutments, the posts of the wooden bridge, the cross walls of `bridge_concrete3`), the solid parts exact to their ends, whether they hold the ground back at the ports, and where a road below would clear the bridge. The deck thickness for the clearance over a road below is the depth over the longest open stretch between the solid parts: 1.68 m for the metal bridge, 4.00 m for the stone arch (3.96 m before: the opening ends now where the arch flanks reach 4 m, and nothing in it is deeper), 2.60 m for the wooden one. Folders are found in any case; a missing archive or part is a warning and the build goes on; only the models used are taken out of the archives (`dayzmake inspect` and `cat`), and the model paths follow the prefix each archive names. The cached catalog is read again once. A bridge model whose faces cannot be used is open over its whole length with a warning; the warnings about borrowed deck thicknesses now come from the catalog, once per model.

- The heights of all roads and junctions are solved as one problem. Every height of every road and the height and tilt of every junction come out of one optimisation (a quadratic program, solved by the new dependency `clarabel`) instead of four steps that each fixed what the one before left over: the junction repair, the profile of each chain in turn, the settling of roads that share terrain cells and the lifts for bridges over roads. The heights no longer depend on the order of the roads. What cannot be kept (a grade over the limit of the family, a crest or a dip sharper than its vertical radius, a bridge that cannot clear the road below, junctions too far apart in height) is broken as little as possible and is reported as before. A road is steeper than its aim where the ground asks for it, at a cost, and not by a rule that gave way after 4 m; a junction is pulled to the height and tilt of the ground and moves as far as the roads around it need (no limit of 3 m; where two junctions are too steep for each other both move, and the rank of a road no longer decides which of them moves less; a junction on a bridge's road rises for the bridge as far as the grade limits and the vertical radius ask, with no cap, and the road below it may be lowered, so a large lift shows only as `road_far_from_ground` when it passes the earthwork allowance); a bridge deck has a bend at each end, which removes the ski jump at a deck end; roads side by side are tied to one height only where the ground under them differs by less than a terrain cell can hold plus a metre, so two legs of a hairpin on a steep flank keep their own heights. On the Berchtesgaden example at `terrain_size = 2048` (`road-analysis`, against the old pipeline on the same code): `road_grade` 1079 to 3 (it is now measured against the hard grade ceiling of the road's family, not against its aim, so part of the fall is the changed measure), `junction_too_steep` 8 to 0, `road_misses_terrain` 4625 to 4317, `road_conflict` 1025 to 900, `road_not_drivable` 208 to 189, the clearance of all four bridges over roads is reached (at the time of the height solve; see the bridges entry for Silbergstraße) (Silbergstrasse 0.5 m before) with no `road_grade` finding within 100 m of them, the roads are placed once instead of twice and the run takes 921 s instead of 1828 s. Bridges over dips are now rare by construction, not only on this example: a road follows the ground into a dip within its limits, so it no longer stands high over the dip a bridge would span (3 before on the example, none now). A build can now stop with "the road heights are not solved" if the solver reports no solution; the message names the size of the problem and the solver's status. The manual (getting started and troubleshooting) describes what is solved and what the findings mean. Library: `naves-core::profile::solve_profiles` and `solve_clearing` return a `Result`, and `solve_profiles_with`, `DeckFloor`, `junctions::repair` and `junctions::raise_floors` are gone.
- Joints of a road less than a metre apart are one height. The placement overlaps the 6.25 m straights of a long road, which put two joints a few centimetres apart; the profile solved them as two heights and the checks read a few centimetres as a steep grade and a sharp bend (`road_grade`). They are now one variable, except across a bridge deck or between two different junctions.
- Junctions on a slope tilt with their through road. A junction used to hold all its joints at one height (a level patch), so two junctions a few metres apart on a slope left no room for the rise (725 of the 1645 `road_grade` findings of the Berchtesgaden example). Now the junction's plane follows the original ground under its through road (a junction piece's own axis, the top road of an overlay, the road a chain end lies on), fitted along that road over 25 m or the patch radius either side, at most the cross fall aim of 8 percent (the plane's fall along the through road is the fall across every road that meets it) and with no fall across it: the joints of a junction piece, the ends and inward joints of the side roads and the terrain patch under a join, overlay or chain end on a road lie on it. A join of ending roads and a junction on a roundabout stay level or on the ring's plane. The check for `junction_too_steep` measures a link between the heights of its two held joints.
- A bridge over a road keeps 4.5 m clearance. Where a road tagged as a bridge crosses another road without a shared node, the underside of its deck (the deck's thickness is measured from the Geometry LOD of the bridge model; each bridge model has its own; a model whose Geometry LOD cannot be read takes the thickest deck of its type, else of all models, and the build warns with its name) keeps 4.5 m from the surface of the road below. The room is made in the same solve as all road heights: the bridge, its approaches and the junctions near it rise and the road below may be lowered into a cutting, each within its grade limits and vertical radius, and the roads within 50 m of such a crossing are not tied to the road below. Where the two together cannot make 4.5 m, the new finding `bridge_clearance` (also in the MCP rule list) says what was reached. The cached road catalog is read again once (the bridge models now carry their deck thickness). Arrays that the game's models store compressed (LZO, 1024 bytes or more) are now decompressed when a model is read (new dependency `lzokay-native`, decompression only).
- A bridge deck lies on its OpenStreetMap line and the road before it closes on the deck's port. The road used to end up to 2 degrees off the deck's heading and the deck was laid along that heading, so a long bridge drifted sideways (3.5 m over 100 m after a bend) and the road behind it started off its line. The deck now keeps the heading of its line; the road before it is fitted to the deck's start, and the deck slides at most 2.5 m along its line, in 0.25 m steps, the shortest slide first, until the road ends within 0.1 m and 1 degree of the deck's port. Where no such slide exists, or the road arrives more than 2.5 degrees off the line's chord (a bridge on a curve), the deck stays at its place and starts where the road ends, with the road's heading, as before (a deck slid by metres put one end over the gap: up to 10 m in an earlier version of this change).
- A road that cannot close against the port of a junction piece moves the junction. When a fit ends more than 0.5 m from its port (`road_gap`), the junction is tried at 6.25 m steps along its through road, up to 25 m each way; the first position that closes the road is taken, else the smallest gap if it beats the unmoved one. The network is placed again with the moved junctions and kept only if it has fewer gaps, loses no junction piece and adds no join without junction; where a through road's gap before a moved junction grew beyond 0.5 m, that move is taken back (one more placement), and if one still grows nothing is moved. Junctions keep 12.5 m from their neighbours, stay off bridges and on a roundabout ring stay where they are. Placement takes about three times as long.
- Roundabouts are built as rings on one tilted plane that follows the slope. A closed loop of `junction=roundabout` (or `circular`) roads is placed as a closed loop of arcs and straights with no junction piece on it; every road that joins it ends under its edge (the overlay rule), at the plane's height. The plane is fitted to the original ground under the ring's road (least squares, tilt limited to the grade ceiling of the ring's road) and the terrain under the ring's road and beside it is shaped to it (the ground inside a ring keeps its height), so that a ring on a steep street needs no flat bench. A ring tighter than the tightest arc of its surface (10 m for the game's roads; most mini roundabouts at a small scale) becomes a plain crossing at its centre (a junction piece or the overlay rule). Open or cut loops stay ordinary roads.
- A road that OpenStreetMap draws twice is placed once. Two roads that run along each other for at least 25 m, closer than half the narrower road's width and within 15° of each other, are one road: the higher one (better surface, then the longer, then the lower way id) stays and the part of the other that runs along it is not placed; where the lower road goes on it ends on the kept road by the overlay rule. Each dropped part is a new finding, `road_duplicate_dropped` (also in the MCP rule list). Paths are not compared; a bridge is compared only with bridges (and a tunnel with tunnels) and is dropped whole, never cut. Cut pieces get the ids `<id>` and `<id>/rest<n>`.
- Where the game has no junction piece for a pair of road types, one road now lies on top of the other instead of the two meeting in a heap: the higher road (asphalt 1, asphalt 2, street, asphalt 3, gravel, dirt track; the longer one among equals) runs on, a lower road ends just under its edge (or is interrupted and starts again under the other edge where it crosses), without an end cap, 5 cm below the higher road's surface. A higher road that ends on a lower one lies on top of it. These places are no longer `join_without_junction` findings and their overlap is no `road_conflict`; the finding remains for crossings where all roads end. A piece of road shorter than half its width between two such cuts is left out.

### Fixed

- The meeting grade (6 %) applies only where a road really ends on another. It applied to every piece of a road within its half width and 12.5 m of any other road's end on the map, also where that end lay beside the road without reaching it, at another height: under the Silbergstrasse bridge on the Berchtesgaden example, the end of a short street at the junction above held five pieces of the road below, 12 to 17 m away, to 6 %. Now the other road's end has to lie on the road (within a metre of its edge), as for the heights.
- A road is cut under an overlay only where the two higher roads cross it. Two higher roads that left a lower road on the same side (a fork onto a lesser road) cut it on both sides of the node and left a hole of about 3 m in it; now the lower road runs on and the higher roads end on it.
- A road stays one chain through a bend at a node with only two roads. Two roads of one surface that meet alone at a node (the end of a bridge cut from a way, or an OpenStreetMap way that only changes bridge, tunnel or layer there) were continuations only if they bent less than 45 degrees; a bridge that began in a bend split the road, and the part before it ended free and overlapped the next without a finding. Now they continue each other up to a bend of 150 degrees (two ends drawn into one node at a sharper angle stay apart); nodes with three or more roads keep the 45 degree rule for choosing the through road. Warnings and `road_gap` findings of a run that does not begin at the first link of its chain (after a tunnel) now name their own stretch, not another.
- A bridge over a dip needs straight road before and after it. A bridge could start at the end of a hairpin (the Kehlsteinstrasse loop), where the road before it could not reach the deck and ended 5 m and 63 degrees short without a finding. At each end of the bridge every point of the road within 12.5 m outside it (also across a change of surface) must now lie within 10 degrees of the model's chord there, and the road over 4 m inside it within 20 degrees. A bridge that passes the 2 m straightness test but fails this is moved along the dip in 0.5 m steps (as far as it still covers the dip, the shorter move first); where no position passes, the dip is filled. Bridges of OpenStreetMap ways are not touched.
- A crossing of two roads of different surfaces gets a junction piece more often: where the game has an X junction only with the roles swapped (the street crossing an Asf1 road has `kr_x_asf1_city` only), that piece is used, turned by 90 degrees, where the through road's fit reaches the crossing. T crossings are never swapped (the Berchtesgaden example has one such crossing and it still has no junction piece, its fit ends 3.3 m from the crossing).
- Roads are drawn in the game. `binarize` could not open the road models, so a normal build had world files without any road piece shown. `naves build` now unpacks the game's `structures_roads.pbo` onto binarize's `P:` drive for the run (and removes it afterwards; the models are never in the mod), and a build fails with the model names when binarize still cannot open a road model, or when it finds no road directions in a world with roads.
- The DayZ client no longer crashes a few seconds after it enters a world with a fine grid. The client takes a surface tile as its unit of terrain detail only when the tile is 256 to 1024 m long; with shorter tiles (terrain cells under 4 m, such as the 6.4 km map at 2048 that was the default) it asks for a terrain texture that is never made. `naves build` (CLI, GUI and MCP) now refuses grids whose terrain cells are not 4 to 16 m long and names a `terrain_size` that fits, a new project gets the finest grid with cells of 4 m or more (1024 on a 6.4 km map), and the Berchtesgaden example grew to a 16.4 km area at half scale (an 8.2 km map) so that it stays at 2048 with cells of 4 m (the added area lies mostly to the south and west; the satellite images have to be fetched again).
- The MCP server uses rmcp 3.9.0, which fixes RUSTSEC-2026-0462; the dependency requirement now enforces it.
- Starting an external tool that was written or replaced moments earlier no longer fails with "text file busy": the kernel releases a closed file's write permission a moment after close, and the spawn now waits that moment out (up to one second).

### Changed

- dayzmake 2.0.0 or newer replaces armake2 as the packing, signing and image tool (<https://github.com/bzed/dayzmake>); Náves runs `dayzmake --version` once and refuses an older version. The setting is `tools.dayzmake` and the variable `DAYZMAKE`; an old `tools.armake2` key and the `ARMAKE2` variable are still read as fallbacks (the setting is saved under the new key only; the variable is deprecated). The road catalog cache stays valid. Packaging: `debian/control` now names dayzmake, for the next `debian/changelog` entry.
- The built-in CA bundle (webpki-roots) is updated from 1.0.11 to 1.0.12.
- The GUI now uses Rerun's design system (the Inter font, light and dark themes that follow the system, modern widgets) — the look and feel of the whole editor changed.
- The palette renders its rows with the design system's list items (hover, selection and focus come with them).
- The settings window is a modal of the design system: a title bar with a close button, and it keeps the keyboard and the pointer away from the map behind it.
- Build: naves-ui uses strum and strum_macros 0.28 (Rerun's re_ui 0.42.0 uses 0.26).
- Build: re-port naves-ui to Rerun's re_ui 0.42.0 on egui 0.37.
- Build: vendor Rerun's design system (from rerun_ui_kit's re_ui 0.38.1 extraction, MIT OR Apache-2.0) as the workspace crate naves-ui; not yet used by the GUI.
- Build: the Rust toolchain pin moved from 1.95 to 1.99 (required by the vendored design system).

### Added

- Bridges over dips. Where a road stands more than 3 m above the original ground over a run (a dip) and the dip is at least 8 m deep, it gets a bridge, or a chain of bridges end to end, when a model fits (the dip at least half a model long, whole models laid evenly over it clear of junctions and dead ends, the road within 2 m of straight over each model); otherwise, and for every dip between 3 and 8 m deep, a dry dip is filled as before and a dip over a stream, river, canal or lake is left and reported by the new rule `road_over_water` (also in the MCP rule list and the manual's troubleshooting section). The build now reads `waterway=stream`, `river` and `canal` lines from the OpenStreetMap files for this. **When a dip gets a bridge the roads are placed a second time, so the road part of the build takes about twice as long.** The ids of the new bridge objects are `road/<stretch>/bridge<n>/<slot>`, so an override on the pieces of a stretch after the first bridge over a dip becomes an orphan (it is kept and reported); the pieces before it keep their ids.
- Every OpenStreetMap bridge is built (see Changed: the part that fits its length). A bridge model shorter than 1 m, or with a width that is not positive, is never chosen.
- Bridges are chosen by surface: gravel and dirt roads get the wooden models, the paved roads the others.
- The new rule `road_far_from_ground` reports a road piece planned further from the original ground than fits its terrain: 30 m on gentle ground, up to 100 m where the ground across the road has a side slope of 0.60 or more (a cut "Cut 40.0 m deep; 30 m fit this ground" or an embankment). The rule is in the MCP rule list and the manual's troubleshooting section; nothing about the terrain or the roads changes.
- The terrain follows the road heights: the ground under a junction without a junction piece is levelled to the junction's height (outside the width of every road there), the uphill side of a road on ground that rises more than 35 % across it is a near-vertical face one cell wide (a player can no longer always walk off a road uphill on steep ground), and two roads or two legs of one road at different heights that come closer than their level strips each keep their own ground, with a face between them; only roads whose widths overlap are still a `road_conflict`. Where roads at different heights are less than about three cells apart more pieces now miss the terrain slightly (either road can), and more footpaths beside a face are reported as `path_too_steep`.
- Roads meet at the height of their junction: every junction gets one height, the median of the original ground within 10 m, and every road that reaches it (the through road at its junction piece, the side road at its end) is held to that height, so errors are no longer inherited from road to road. Junctions too close together for their heights both move, and what cannot be kept is the new rule `junction_too_steep`. Gravel and dirt tracks no longer take the 6 % grade of a meeting. The manual's "Roads" and troubleshooting sections and the MCP rule list name the new rule.
- The road profile keeps its grades over the run between the joints of a chain (not the length of a piece), smooths joints that are close together as one, and keeps the grade limits between two junction heights. A junction holds as little road as it can: one joint where a road passes it, the end where a road ends, both joints of a junction piece, and only the roads that belong to the junction (a parallel street or a road above it is not held). A junction is pulled to its ground and moves as far as the roads around it need; a link that cannot be kept within its grade limit is reported as `junction_too_steep`. The vertical radius is kept across a junction height. A link between two junctions is the road between the joints that hold their heights. More `road_grade` findings are reported than before: the grades are measured over the true run of each piece, and the junction heights are fixed.
- Roads that run closer together than the terrain grid can tell apart (hairpin legs, streets side by side, junction arms) are brought to the height one terrain cell can hold between them, in the same solve as all other heights, where the ground under them lets it. This replaces the earlier switchback pass.
- Level 4, Roads and paths, in the GUI: the layers **Roads** (true width, white casing), **Paths** (dashed) and **Drivable** (green, amber, red with cross ticks, grey), and **Terrain changes** under Terrain (cut and fill); a panel with the numbers of the network; click a road for its model, surface, grade and where it was generated from; what is wrong with the roads in Problems, with positions. The roads are generated in the background when a project with OpenStreetMap files opens; the road layers wait for them. A missing tool is named in the panel, with a button that opens the settings.
- MCP: `render_topdown` takes `layers` (`terrain_changes`, `too_steep_to_walk`, `roads`, `paths`, `drivable`), and the new tools `roads_stats` and `validation_list` (optionally for one rule) report the generated roads.
- `naves build` builds roads and paths from the OpenStreetMap files in `sources.osm`: `highway` ways become the game's own road pieces (asphalt, streets, gravel and dirt, junctions, end caps, bridges) laid along the OSM line, with the terrain shaped to fit them (benches on valley sides, embankments, cuttings; held to a slope limit, reaching up to 60 m), the road beds and footpaths painted on the ground, and the objects written to the world file. The pieces are read from the DayZ Server install (`addons/structures_roads.pbo`) through armake2 and cached per user; no model is copied into the mod. The result is checked on the final terrain, and findings (a road that cannot be driven, a piece in the air, a path too steep to walk, a road in a lake, roads that meet without a junction, tunnels left out) go into the build warnings and `build/report.json`. **The drivable and walkable limits are provisional**, pending measurement in the game. Edits go in `edits/overrides.toml` and survive a rebuild. A navigation mesh made earlier no longer fits the new terrain; the build warns. New manual section "Roads".
- A command palette (Ctrl+P) in the GUI: type words, Enter does it. It lists the levels, the level's tools and the build, and picking an entry is the same as pressing its shortcut.
- A settings window in the GUI (the Settings button in the dock, or F2) with Keyboard, Map and External tools. Every shortcut can be changed; a key already in use asks before it is replaced; Esc, Enter and F1 cannot be changed and Tab and Shift+Tab cannot be assigned. The Map tab sets the wheel direction, how strongly the other levels fade, the interface scale, whether the stack unfolds with animation, and the base map and layers a project opens with. External tools shows each path and where it comes from. Everything is saved at once in the per-user `settings.toml`; a damaged file is shown and never overwritten. New manual page "Settings".
- Per-user settings in `settings.toml` in Náves' configuration folder (`$XDG_CONFIG_HOME/naves`): the `[tools]` table names the paths of armake2, Steam, DayZ Tools, DayZ, DayZ Server and Proton. An environment variable still wins; the settings come before the search. `naves build`, `naves mcp` and the GUI use them, a path that does not exist is named, and a damaged file is a warning and is left alone. New: `DAYZ_SERVER` is documented.
- The GUI's bottom dock has the tabs Build and Problems. Problems lists the warnings and the error of the last build, the notes of the imagery merge and a setting that was not saved; a row with a position (and F8 and Shift+F8) takes the map there, and diamonds mark them on the map.
- Click in the GUI map to read a point in the active level (position, latitude and longitude, height and slope in Terrain; the ground class in Ground), Alt+click to pick across levels, Esc to clear, F to frame it and Shift+F to frame the whole map.
- Switchable map layers in the GUI, under the active level in the stack, starting with **Too steep to walk** (hatching over ground steeper than 60°, a provisional limit). H hides the active level, Shift+H shows the other levels in full; they are drawn at 40 % otherwise. New `naves_core::render::render_layer`.
- Keyboard shortcuts in the GUI, from one table: the digits 0 to 2 go to a level, Ctrl+B builds, F1 lists the keys that work in the level you are in, Esc closes the list. While a text field has the keyboard, no single key fires. The table already holds the final set of keys of the editor; a key whose action is not built yet does nothing. New manual page "Keyboard shortcuts".
- The GUI is built around the stack of levels: Project, Terrain and Ground (keys 0 to 2), each with its own left panel, a band in the level's colour on top of the map and a status line below it. The base maps (Relief, Slope, Height, Ground, Imagery) moved to the right column; "Hillshade" is called Relief and "Surface" Ground there. The panels fold on small windows.
- The GUI sets the imagery brightness (`[imagery] brightness`), and the Imagery map (GUI and MCP) shows the imagery with it, as the build makes it.
- The GUI lists the imagery sources for the area of the project and fetches them in the background (with progress and cancel), shows the files in their order with up, down and remove, accepts files of your own once they have a credit and a licence, and shows what the merge found out about each file.
- `naves imagery fetch <id>` (and the MCP tool `imagery_fetch`) downloads imagery from a catalogue source for the area of a project into its `imagery` folder and lists the files with their licence in `naves.toml`: mosaics from a WMS in tiles, Sentinel-2 scenes from a STAC search (the clearest ones of the last two summers, or of the dates given), cropped to the map. `naves build` still never uses the network. `make ca-bundle` (CI weekly and at every release) checks that the bundled CA list is the newest.
- `naves imagery list` (and the MCP tool `imagery_options`) shows which imagery sources exist for the area of a project, with pixel size, licence and a NON-COMMERCIAL mark; a user file `imagery-sources.toml` in the configuration folder can add sources. New manual chapter "Imagery".
- An **Imagery** overlay in the GUI map and in the MCP `render_topdown` tool shows the merged imagery (ground without imagery is checkered). The GUI lists the imagery files with their licences, says "Non-commercial map" when a file that touches the map is non-commercial, and shows the merge's notes in the log.
- `naves build` paints the satellite images of the terrain from the GeoTIFF files in `sources.imagery`: files that overlap are matched in colour and merged by sharpness with soft edges, and `[imagery] brightness` sets the brightness. A map that uses a non-commercial file says so in `ATTRIBUTION.txt` (mod and mission), in `mod.cpp` and in the build warnings; the credits of the files used are written to `ATTRIBUTION.txt`, and the mod folder now holds a `mod.cpp` with the name of the map.
- Project file: `sources.imagery` lists satellite or aerial GeoTIFFs with their attribution and licence (`non_commercial` is required where the licence says NC), and `[imagery] brightness` sets how bright they are drawn.
- `naves build` paints the ground from ESA WorldCover land cover and OpenStreetMap water, rock and built-up areas (`sources.land_cover`, `sources.osm`); the slope and altitude rules apply only where neither says anything. The build warns when the files do not cover the map or an extract cuts polygons, and writes `ATTRIBUTION.txt` (Copernicus, WorldCover, OpenStreetMap as used) into the mod folder.
- The GUI shows the build's warnings in its log. OpenStreetMap extracts are merged before areas are built, so a polygon that every extract cuts at its border is whole, and only rings on the map are counted in the skipped-rings warning.
- A **Surface** overlay in the GUI map (with a legend) and in the MCP `render_topdown` tool shows the ground classes; the GUI lists the land cover and OpenStreetMap files.
- The terrain has four ground layers (grass, rock, forest, soil); the ground of each map cell is decided in one place (`SurfaceGrid`).
- Project file `naves.toml`.
- Copernicus GLO-30 GeoTIFF DEM input.
- MCP server `naves mcp`: `project_get`, `project_set`, `heightmap_stats`, `render_topdown` and `build` for AI clients over stdio.
- GUI (`naves gui`): project settings that save to `naves.toml`, a pannable top-down map (hillshade, slope, height) and a build button with a live log.
- Project file: `sources.land_cover` (ESA WorldCover) and `sources.osm` (OpenStreetMap extracts) list the data that will paint the ground surfaces.
- `naves new` creates a project, `naves build` builds the signed mod and the server mission.
- Binarize worlds with DayZ Tools under Proton (sandboxed, with a timeout); the build checks for armake2,
  DayZ Tools and Proton up front and names the variable to set.
- World `config.cpp` and server mission generation (the player spawns in the middle of the map). The world
  inherits Livonia's sky, weather and terrain materials by reference and packs a `ce/` folder from the installed
  server mission; the game client needs both.
- Navigation mesh support: the world config has a `Navmesh` class (inherited agent and link types, seed in the map
  centre) and `naves build` packs `<project>/navmesh/<world>.nm` when it exists; the manual describes how to make
  the mesh with DayZDiag and Flare Navgen.
- Procedural surfaces: a hillshaded satellite image, a grass/rock mask (rock above 35° slope and above a real
  altitude of 2100 m) and a tile material for every terrain tile.

### Changed

- A new project has a terrain grid of 2048 (`land_size = 256`) instead of 1024, and the Berchtesgaden example is at 2048. A project file that names a size keeps it. `land_size` has no default in a project file: a file that names only `terrain_size` is refused with an error that names `land_size` (it was never paired with a default). The example's build through binarize takes about 400 s and gives a 233 MB PBO. **Known problem in the game: no road piece is drawn, because `binarize` cannot open the road models** (see `examples/berchtesgaden/README.md`).
- The drivable limits of tracks follow a car at its best and a 4WD: a gravel track is not drivable above 40 % and a dirt track above 50 % (before 30 % and 28 %); asphalt and streets keep 30 %. Tracks in the mountains are not expected to be drivable by an ordinary car. Estimates, not driven in the game.
- Road alignment, measured on the Berchtesgaden example with all of the above: the road that cannot be driven is 5.64 km long at 1024 and 5.05 km at 2048 (27.5 and 21.4 km before the alignment fixes), `road_conflict` 749 and 1130 findings, `road_misses_terrain` 4604 and 4015, `road_grade` 1640 and 1409. More pieces miss the terrain slightly with the final rules than with the earlier ones, while the conflicts fell. The numbers and what is left are in `docs/research/2026-11-10-road-alignment.md`, section 7.9.
- Earthworks follow the hillside: a cutting is 45° and an embankment 34° on gentle ground and both get steeper with the natural slope, up to 63° and 45°. A cutting in a steep hillside can be too steep to walk up; the downhill side can always be left on foot.
- A road gives up its grade aim before it leaves the ground, up to the ceiling of its family (nine tenths of what vehicles manage). Such pieces are amber (**Steep**), not not drivable.
- A junction piece is level, at its junction's height. The 6 % grade at a meeting applies only to a road between a free end and a junction, on asphalt and streets (gravel and dirt tracks keep their own limits, and between two junction heights the grade limits of the road apply), and a road is gentler in a tight bend so that its inner edge stays within the family's aim.
- A road's profile is limited by a vertical radius per family (600 m on `asf1` down to 60 m on a dirt track) instead of one change of grade per joint, so a short piece no longer bends more per metre than a long one; the grade excesses are measured on the joints of the solved profile.
- The road limits are in one place (`naves_core::limits`): the steepest grade a car climbs is 30 % on asphalt and streets (was 35 %); gravel and dirt tracks have their own limits, 40 % and 50 % (see the entry on the drivable limits of tracks), with aims of 18 % and 25 %; and a road may be tilted across by up to 20 %, with 8 % as the aim (was one hard limit of 5 %). A road between its family's aim and those limits is **Steep** (amber) instead of not drivable. The limits are estimates from real vehicles, not measured in the game yet.
- The GUI's look: boxes, radio buttons and fields have an outline that shows on the panel, selected rows are a light green that ink reads on, tabs are marked by a bar instead of a filled button, and keyboard focus is a green ring (white or ink on a coloured level row). The shortcut sheet (F1) is centred and has no shadow.
- The GUI map moves with Space + drag or the middle mouse button; the left button no longer pans.
- `naves.toml` with an option that Náves does not know (a typo, or an option of a newer Náves) is rejected with the option named, in the CLI, the GUI and over MCP, instead of being read and dropped when the file is saved again.
- Lighter baked shading on the satellite images: rock faces were nearly black.

### Fixed

- The fuzz seeds that are copies of the Copernicus, ESA WorldCover and OpenStreetMap test fixtures (`dem_tile`, `imagery_tile`, `landcover_tile`, `osm_read`, `osm_ways`) carry the licences of those fixtures in `REUSE.toml`, not AGPL-3.0-or-later. Only the labels changed.
- The ground under a bridge keeps its height: the road on either side now ends flat at the abutment and its earthworks no longer spread under the span (a 25 m bridge used to have the whole gap filled to deck level).
- A bridge deck is held to the ground at its abutments, not to the valley floor under it, so a deck over a gorge stays at bank height instead of pulling the approaches down into cuttings.
- `edits/overrides.toml` with `nan` or `inf`, or with an empty or non-ASCII model name, is refused when it is read, with a message that names the object and the field (it used to reach the world file as a NaN transform, or fail late in the world writer).
- The ids of the cut ends of roads that leave the map no longer depend on which other roads cross the map edge, so edits on those roads stay attached when the OpenStreetMap data changes. **Edits made on roads at the map edge before this change lose their object once** (a warning names each); delete or redo them. An edit that replaced a model and lost its object now stands where and as turned as the object did (`generated_yaw` in `overrides.toml`, optional; older files read as 0).
- `road_grade` findings for a crest or a dip that is too sharp now say so ("vertical radius 40 m, the minimum is 60 m") instead of "Grade 1 % exceeds the limit of 0 %".
- The road bed is painted under the road pieces that were placed, not along the OpenStreetMap line, and a short OpenStreetMap bridge that was placed as ordinary road pieces gets a bed too.
- A road that ends on another now lies on the other road's ground for as far as that ground reaches (up to eight variables inward, within half a width and 1.5 cells of its centre line), instead of leaving it after the first joint. This removes the step where the side road's surface left the through road's.
- A bend is measured along the bend, not along its chord: the grade and the cross fall of an arc are read along the arc and at right angles to it, so a tight arc on a grade no longer reports part of its grade as cross fall.
- A road that ends near another road no longer takes its height when it does not lie on it: a chain end now only meets a road whose surface it is on (within its half width, or on a junction piece, whose side ports reach beyond the through road's edge), and it takes that road's height where they meet, interpolated between the joints - not the height of whatever joint happens to be within 10 m. This makes side roads level where they join, between the joints of the road they meet.
- The reported grade violations (`road_grade`) are measured on the heights that are actually used, after close roads have been brought together - not on the heights the chains had before. Most of the findings are hairpins and other places where roads that share ground cannot both keep their limits.
- A small real change in one of several overlapping images (a field, snow on a slope) no longer leaves a halo in the merged satellite image: cells are also compared with their neighbourhood.
- `naves imagery fetch` lists fetched files with a `/` in `naves.toml` on every system, so a project written on Windows builds on Linux.
- A missing imagery file is reported as missing (not as a decoding problem with a JPEG hint), with the `naves imagery fetch` command to get it again when a fetch wrote it; imagery of a large map is fetched coarser instead of failing above 16 000 pixels.
- Imagery of very different brightness (aerial photographs next to a satellite scene) is matched in brightness: the gain limits were too narrow, the change threshold could not recognise darker cells, and a gain per colour channel tinted rock green; the merge now uses one gain for all channels and keeps the colours of the sharper image.
- `naves imagery fetch` names the clearest scene and suggests other dates when every scene of the default dates is cloudy, and writes the files with the usual mode instead of a private one.
- Terrain images with real detail (photographs) no longer make `binarize` stop: `img2paa` of armake2 marked mipmaps as LZO that it had stored uncompressed, and Náves now clears the mark (armake2 itself is fixed too).
- The game client no longer crashes a few seconds after entering a generated world. The world now uses
  Livonia's grid geometry: `grid.land_size` must be exactly `grid.terrain_size / 8` (default 128; other values
  are rejected with the right value named) and the surface tiles are 8 × 8 land cells at 60 pixels per cell. The
  GUI and `project_set` derive the land grid from the terrain grid. Existing projects need `land_size` changed and
  their navigation mesh regenerated.
- The terrain no longer looks dark red in the game: the satellite and mask textures get the `AVGC`/`MAXC` (and,
  on masks, `FLAG`) tags that armake2's `img2paa` leaves out.
- The terrain shows its satellite images instead of a flat colour per tile with straight edges: the build removes
  the byte armake2's `img2paa` appends to LZO-compressed mipmaps, which the game cannot read.
- The no-data value of a GeoTIFF (for example -9999) counts as a gap in the elevation data, not as a height.
- Saving `naves.toml` keeps the file's permissions and syncs it to disk before it replaces the old file.
- A failed build keeps the mod and mission of the last good build; a new build replaces them only when it is finished.
- Relative paths in `ARMAKE2`, `PROTON` and similar variables work. External tools no longer inherit stdin, which is
  the protocol stream under `naves mcp`. On Windows, Proton is not required and Steam is found in its program folder.
- The generated mission has no gas zones at Livonia's positions. Still from Livonia: `areaflags.map` and the wildlife
  territories.
- `naves mcp`: `project_set` and `build` run one at a time, and the heightmap follows edits of `naves.toml` from
  outside. The GUI runs one heightmap job at a time and does not reload the elevation data when the name changes.
- The sun is in the right part of the sky: the world config writes the latitude with the game's sign (positive to
  the south).
- Surface masks select the right layers: grass is black and rock red at full alpha. Before, grass showed the rock
  texture and rock showed nothing.
