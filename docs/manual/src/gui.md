<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# GUI

```sh
naves gui [<project folder>]
```

opens the project in the current folder (or the one you name) in a window titled *Náves – (project name)*.
The window shows the project, reads the terrain, lets you shape it and place models on it, and builds both.

![The editor: the Terrain level with the map, the project panel and the dock](images/editor.png)

*Level 1, Terrain. The chrome is Rerun's design system (`naves-ui`): the GUI is dark by default (light and the system theme are in Settings, Map), the font is Inter. The data is the Königssee crop of the test fixtures (`tests/fixtures`: Copernicus GLO-30); the map is the heightmap render.*

## The stack (right)

The right column is a stack of **levels**, drawn like a geologist's column: level 0, Project, at the bottom, and
what lives on the ground above it. Click a level, or press its number, to work on it. The active level is
the thick row in its own colour. A level appears when it can do something; today these are:

| Key | Level | The left panel shows |
|---|---|---|
| 0 | Project | the project settings (below) |
| 1 | Terrain | *Heights* (map size, vertex spacing, lowest and highest point), *Elevation files* |
| 2 | Ground | *Ground cover* (the share of the map for each ground class), *Sources* (land cover, tree cover and OpenStreetMap files) |
| 4 | Roads and paths | *Items* (the classes of line and every model of the game), *Road network* (length and numbers of the placed roads) |
| 7 | Objects | *Items* (every model of the game), *Placed models* |

Every level but the project ends with *Earthwork shapes* (see [Earthwork](#earthwork)).

Every level is generated in the background when the project opens and again when its inputs change (an import, a
fetch, a change of the sources or the area in the project settings); you never press a key for it. While a level is being generated, its row shows a
spinner in place of its number and ends with *generating*; the head of the left panel says the stage, for the roads
for example "Placing the roads, 3 of 6 stages" (reading the data, reading the road pieces, placing the roads,
shaping the terrain, planting the vegetation, checking the roads). The roads and the objects come out of the same generation, so levels 4
and 7 show it together. A level that could not be generated shows `▲` and *failed*; hover the row, or open the
level, to read why.

One generation of the roads runs at a time. When you press Ctrl+R, edit a road, the terrain or an object, or change a setting
the roads depend on while one runs, it is stopped and a new one starts with everything you changed; however often you do that
meanwhile, one follows. Stopping takes a few seconds, and up to a minute on a large map while the streams are read; the level says *Stopping the last
generation* for that time.

Hover a row to see its key; **F1** lists all [keyboard shortcuts](shortcuts.md) of the level you are in, and **Ctrl+B** builds.

### Layers

A level can have **layers**: things drawn over the base map. They are in the stack, under the active level, as
checkboxes. Switching one on shows its key under it (the symbol as drawn on the map). Level 1 has **Too steep to
walk**: diagonal hatching over ground steeper than 60° (a provisional limit, the steepest slope of the Livonia
navigation mesh, so the layer may miss some ground that is too steep, but never marks walkable ground), and
**Terrain changes**: what the roads did to the terrain, cut in earth brown and fill in blue, stronger the more
(half opaque from 5 m, nothing below a quarter of a metre).

Level 4, **Roads and paths**, has **Roads** (at their true width, at least a pixel and a half, with a white casing so
that they read on every base map), **Paths** (dashed, brown) and **Drivable**, drawn along each road piece: green
for a piece vehicles can drive, amber for one that is steeper or more tilted than its family is aimed at but still drivable, red
and twice as wide with cross ticks for one that cannot be driven, grey for a track that only has to be walkable.

Level 7, **Objects**, has **Objects**: every object the generation placed (road pieces, junctions, bridges, the
models you placed) as its outline in the dark road ink over a light fill, the way the game's map draws buildings,
and the deck of every bridge. An object the game's catalogue does not know is a small square. **Trees** shows the
generated trees, bushes and hedge plants as a small dark green mark each, once the view shows less than 2 m in a
pixel (zoomed out there is none); in the 3D view each is a box. See [Vegetation](vegetation.md). The trees are not in the list of objects. In a close view of the map, or in the 3D view, a click on a tree
selects it (its id begins with `veg/`), **G** moves it and **X** takes it away, like any generated object; **Reset**
in its properties brings it back. The layer is listed in Settings, Map, with the other layers you can start with.

The road and object layers appear when the roads are generated, which takes a moment after the project opens (the stack shows
a spinner on the level and its head says the stage); they are not drawn before. The roads need the sources listed in `sources.osm` and
the DayZ Server install: without the install the panel says what is missing and has a button that opens the settings.
**Click a road** to read its model, surface, grade, cross fall, distance from the ground and whether it can be
driven, and where it was generated from. What is wrong with the roads is listed under Problems, each with its
position.

![Roads, paths and drivability over the hillshade](images/map-layers.png)

The levels you are not working on are drawn faded, at 40 %, so that you see what you work against. **H** hides the
active level, **Shift+H** shows the others in full; making a hidden level active shows it again. Layers and the
active level belong to the window and are not saved in `naves.toml`. Switching, fading and hiding draw nothing
anew.

A 3 px band in the active level's colour runs along the top of the map, and a line below the map says what
you can do (on level 0, that every level is generated on its own and a digit goes to a level). The numbers never change: key 4 is Roads and paths.

The right column has the same [sections](#the-level-panel-left) as the left panel: **Base map**, then **Levels** (the
stack), then **Selected** while something is selected (or **Picked model** while a model picked in the list waits to
be placed). *Base map* holds the box *Problems on the map* and the **base maps**, one at a time: **Relief** (shaded, sun in the north-west), **Slope**
(green flat to red at 45° and steeper; the surface painter makes ground above 35° rock), **Height**, **Ground**
and **Imagery**.

- **Ground** shows the ground classes Náves will paint, in the colours of the satellite image, with a legend
  under the row: grass, rock, meadow, scrub, farmland, orchard, the two forest floors, soil, settlement, the
  water bed, tarmac, snow and sand ([Ground](ground.md) says what gives each class). It is decided from the land
  cover and OpenStreetMap files of the project, and from slope and altitude where they say nothing, exactly as
  the build does. The map takes a little longer to appear when the project lists such files.
- **Imagery** shows the satellite or aerial images of `sources.imagery`, merged as the build merges them, so
  you can check the result before a long build. Ground that no file covers is drawn in a checkered grey, so
  a gap cannot be mistaken for ground. Without imagery files the map says how to add them.

Around the map, where there is no map, every base map is one plain dark colour, the colour around the map view,
so that the edge of the map is easy to see; the layers draw nothing there.

On a small window the bottom dock folds to its button row (below 560 px of height), then the left panel to
a thin strip with a button that opens it (below 900 px of width). The map stays. The
[agent chat](agent.md) shares the place of the panel on its side when the window is too narrow for it.

## The level panel (left)

The left panel belongs to the active level. It opens with the level's **head**: a bar in the level's colour, its
number and name ("4 Roads and paths"), and a line on what the level is about. It matches the active row of the
stack, so you always see where you are.

Under the head the panel is cut into **sections**. A section has a title, often with a count or a length at its
right ("2 files", "8192 m"), and a thin line under it. Click the title to fold the section, or to open it again; the
window remembers this until it is closed. A list of files shows each file's name on one line, cut with "…" when it
is too long; hover a name to see the whole path.

## Project settings (level 0, left)

The fields of [`naves.toml`](project-file.md), in six sections:

- **Place**: name, centre (latitude, longitude) and real extent.
- **Map size**, with the size of the map in metres at its right: both scales and the two grid sizes, and under them the
  distance between heightmap vertices.
- **Water and railways**: two switches, **Build rivers, streams and lakes** (`[water] build`) and **Build railways** (`[rail]
  build`). A change generates the roads again. With the water the generation takes several times as long, so switch it off
  while you shape the terrain and on again before you build; see [Water](water.md).
- **Satellite imagery**: the brightness of the imagery, its files, and the imagery you can fetch for the area.
- **Sources**: the elevation, land cover, tree cover and OpenStreetMap files. They are edited in `naves.toml` for now; see
  [the project file](project-file.md#sources). Changing a list reloads the map. The tree cover files are for the forests
  of the [vegetation](vegetation.md#measured-tree-cover).
- **Mods**: see below.

A change is checked at once and saved to `naves.toml` when it is valid. A value that is out of range is **not**
saved; a red line under the head of the panel says which field and why, and the file stays as it was. A saved change
recomputes the map. Nothing is placed on the project, so level 0 has no item list.

When the project lists no OpenStreetMap file at all, **Fetch OSM data** under them downloads the data of the map's
area from the Overpass API, lists it in `naves.toml` and imports it (the same as `naves osm fetch`); it runs in the
background like the import, and the button gives way to the two below once the project lists the extract.

When the project lists OpenStreetMap files, **Import OSM data** under them makes the project's own copy of that data
(the same as `naves osm import`): it runs in the background, the log shows its progress (a line at the start of every pass over the extracts) and the line under the button
the result. It adds only what the copy lacks, and does nothing when the copy covers the map. **Refresh…** asks first,
then reads the files again and replaces the copy; road edits whose OpenStreetMap original changed are listed
afterwards. After an import that added or replaced something, the ground, the roads and the road data for editing are made again
from the new copy (the elevation files and the imagery are not read again); an import that finds nothing to do
changes nothing on the map.

While the copy is missing, does not cover the map (after you moved it in Settings, or added an extract) or is damaged,
the map is still drawn, with the ground decided without OpenStreetMap: no water, rock or built-up land from it, and
nothing in its place. A banner above the map says why and has the **Import OSM data** button, and the Ground panel
says that its shares leave that ground out; the roads wait for the
copy, and an agent that asks for the ground surfaces is told to import first. A build needs the copy: when it stops because there is none (or
the map's area left it), the build panel offers the same **Import OSM data** button under **Build**.

## Map (centre)

A top-down view of the heightmap, north up.

- The **right or middle mouse button + drag** and **W A S D** move the map. A left drag belongs to the tools of the
  editor; a right click without moving or **Space** finishes a line. **Scroll** zooms in and out around the pointer.
- **Click** reads a point in the active level: in Terrain its position, latitude and longitude, height and
  slope, in Ground the ground class, or the painted area the point lies in (see
  [Painting the ground](#painting-the-ground)). The result is in the section *Selected* under the stack (it is there only while
something is selected), and a ring marks the point. **Alt+click** picks in
  the highest level that has something there and switches to it. Levels you hid (H) pick nothing. **Esc** clears it.
- **F** centres the map on the selected point, **Shift+F** shows the whole map.

The window draws with the graphics card through wgpu (Vulkan, Metal or DirectX 12). Where none is usable, it starts
again with OpenGL and shows the map alone; **Ctrl+Tab** then says that the 3D view needs a graphics card. `naves build`
and `naves mcp` never need one.

### Moving around

The left hand works the keyboard and the right hand stays on the mouse. Hold **W**, **A**, **S** or **D** to pan the
view north, west, south or east, and **Q** or **E** to zoom out or in; **Shift** makes it three times faster,
**Ctrl** three times slower. The wheel and the right and middle mouse buttons still work. **Esc** cancels what you are doing and
goes back to Select. The digits **1** to **6** go to levels 1 to 6; **Alt+1** to **Alt+4** go to levels 7, 8, 9 and 0
(the digits **7**, **8**, **9** and **0** work too). See [keyboard shortcuts](shortcuts.md) for the whole table.

![The map close up, with the slope hatching where the ground is steeper than 60°](images/map-slope.png)

The project panel has a section **Satellite imagery**:

- **Available for this area** lists the sources of the [imagery catalogue](imagery.md) that have something for the
  area, best first, each with how much of the map it covers, its pixel size and its licence. A source that does not
  allow commercial use says **non-commercial** in words. **Fetch** downloads it into the project in the background:
  the log shows the steps, **Cancel** stops it and leaves no half-written file, and one fetch runs at a time. For a
  source of scenes you can type the dates (`YYYY-MM-DD`) of the search next to *Dates for scenes*; without them the
  last two summers are searched. The files appear in the list of files and the Imagery map updates.
- The **files of the project** (*Files*), each by its name (hover it for the path), in the order that decides among equally sharp images (the first is drawn on top),
  with **Up**, **Down** and **Remove**. Remove only takes a file off the list; it stays in the project folder, and the
  GUI says so. Under the list, one line per file tells what the merge found: how much of the map it covers, how much of
  that other images cover as well, and the colour correction applied (or that its colours are kept).
- **Brightness**, at the top of the section, sets `[imagery] brightness`; the Imagery map shows the result at once.
- **Add your own file** takes a path inside the project folder, a credit and a licence; the file is accepted only when
  all are there, and a licence with `NC` in it needs the box *The licence does not allow commercial use*.

The section lists the **satellite imagery files** with their licences. A file whose licence does not allow
commercial use says so in words, and a line **Non-commercial map** appears when such a file touches the map.
Notes of the merge (a file that overlaps no other image, so its colours are not matched) appear in the log.

If the project has no elevation files, or the files do not cover the area, the map says so instead of drawing.

## 3D view

**Ctrl+Tab** switches between the map and a 3D view of the same map: the terrain with the base map and the layers
draped over it, lit by a sun at noon. It opens at the place the map shows, looking north from the south at 45°, and
the map opens at the place the 3D view looks at when you switch back. The view is there only when the window could
start with the graphics card (see above); otherwise **Ctrl+Tab** says why not. It needs no more than the card the
window already uses, and it is drawn only while you look at it.

The mouse and keys are those of Workbench:

| Input | In the 3D view |
|---|---|
| Right button + drag | Look around, the camera stays where it is |
| **W A S D** | Fly forward, left, back and right (hold; also while the right button is down) |
| **Q** and **E** | Fly down and up |
| Wheel while the right button is down | Flies faster or slower |
| Middle button + drag | Move the camera sideways, up and down |
| **Alt** + left button + drag | Orbit round the point under the pointer where the drag began |
| Wheel | Move towards the point under the pointer (away when you scroll down) |
| Left button | The tools, as on the map: a click reads a point, a drag draws or brushes |
| **F** and **Shift+F** | Look at the selection, or at the whole map, from above at 45° |

**Shift** flies three times faster, **Ctrl** three times slower. The camera is faster the higher it is above the
ground, and it never goes under the ground. Settings → Map → *Invert the zoom direction* turns the wheel around here
too. Clicks, drags and the pointer reach the tools as ground points, so reading a point, selecting and drawing work
in 3D as on the map. Against the sky an object can be selected and a model placed on its top; a click there does
nothing with the tools that work on the ground: the brushes, roads, areas and earthwork. The markers of the selection
and of the problems are drawn in the 3D view too.

The editing overlay (the brush circle, ways, earthwork outlines, footprints) lies on the ground in the 3D view, a little
above it, and follows the relief. It is drawn over the picture without a depth test: a shape behind a hill shows
through.

The 3D view shows the terrain the game gets: once the roads are placed, the ground they shaped (cuts, embankments,
bridge approaches), before that the DEM with your terrain edits. While you drag a terrain brush the view shows the
result at once, on the tiles under the brush only. When you let go, the roads are fitted to the new terrain again in
the background when the roads could be placed (otherwise press Ctrl+R); the old roads stay on the map until the new
ones are there, and the view keeps the shaping of the old roads and your stroke meanwhile, then switches to the
terrain the new roads shaped. This starts by itself after every terrain edit. It also makes the plants, forest objects
and rocks again and so takes longer than the roads alone: on the Berchtesgaden example by about 40 seconds. The rivers, streams and
lakes take about another minute there. To work faster, turn off [the plants](vegetation.md#turning-them-off) and
[the water](water.md) while you shape the terrain.

The whole map is draped as one picture of up to 4096 pixels on a side; layers and the base map are drawn again when
the map changes (an edit, a new build), not when you fade a layer.

### Objects

Every object the build places, except the wires of power lines, and every model you placed stands in the 3D view where
the game will have it: turned, leaned and scaled as the world file says, at the height it gets there. A **building** or a
**prop** shows its own shape with its own textures, the ones of the game and of the chosen mods alike, as soon as the view
has read it: you see the walls, the roof, the windows and the doors. Not shown is an object that an edit keeps after the
build stopped making it (the finding [`orphaned_edit`](troubleshooting.md#roads)): it is in the built map, but has
nothing in the view.

These stay boxes, as large as the model:

| Box | Object |
|---|---|
| Light sand | A building or a military structure that is not read yet, or cannot be read |
| Dark green | Trees, bushes and other plants |
| Blue | A prop that is not read yet, or cannot be read, and the surface of a river, a lake or a pond |
| Light grey-blue | Bridges and bridge panels |
| Almost black, flat on the ground | Road pieces and junctions |
| Grey, 1 m, with an orange diamond over it | A model that neither the game nor the chosen mods have, nor the [plants of Náves](#every-model-of-the-game) |

A model becomes a box again when it is too far to be seen at all: where its longest side is shorter than 12 pixels on
the screen, the box says what stands there and the model is not read at all. A model that is being read, one that could
not be read (a file that is damaged or missing), and one beyond what a frame may draw (10 million triangles of models) or
beyond the memory for them (512 MiB, about a hundred large houses) keeps its box as well. So does a model without a
single solid pixel in its pictures, such as the surface of a river, a lake or a pond: such pictures are see-through or
hold no colour at all. A selected object and the one under the pointer are the exception: they show their model whatever
their size and the budget say, so that a click always shows what was clicked. The nearest models come first; where the
memory fills, the models that are out of sight go first, the one that has been out of sight longest before the others,
and then the farthest of those that are in sight, and a model that went is not read again while there is no room for it.
Nothing of this is in a file: the view reads the models from the game and the mods.

The **Models** button under the compass rose switches the models off and on again. While it is off, every object is
drawn as its box and no new model is read. The button shows a house from the front, with a bar in the accent blue along
its lower edge, while the models are on; while they are off it is a plain cube. Switching them on again brings back at
once what was read, and the choice is kept for the next start, in [the settings file](settings.md#the-file).

Road pieces and junctions lie on the ground by their four corners. In the game they follow the ground everywhere; the
view draws them over the ground between the corners where that is up to 43 cm higher. Far away, where the ground is drawn
coarser (beyond about 0.9 km with cells of 4 m), that is 1.6 to 12.8 m instead. Where the ground bulges more, in less than
1 % of the area of the roads, it covers a part of the box: that is a flaw of the picture, not of the road. Seen very flat
over uneven ground, a road can also show through a low rise of the ground before it. A road covers the ground only: what
stands on it is drawn over it, so that you see a plank on a road and can click it. Where road pieces overlap, one of them is
drawn on top, and a click takes that one; while the layer is faded, the overlaps are darker than the rest of the road.

A bridge keeps its box, and the box ends at its deck, so that you see the deck and what stands on it, and **Place**
puts a model on the deck. What a bridge has above the deck, such as the truss of the metal bridge or a railing, is not
shown.

The objects belong to the layers **Objects** and **Trees** of level 7: switch a layer off and its objects are gone, and
on another level they fade with it, models and boxes alike. The [forest objects](vegetation.md#forest-objects) go with
**Objects** and the [rocks](vegetation.md#rocks) with **Trees**. The outlines that the Objects layer draws on the map are
left out in 3D. With the Select tool, what a click would select gets a blue outline and what is selected is blue all
over, drawn over the model; a bridge is marked as a whole. Picking, selecting, moving and placing work on the box
whatever is drawn there, so a click takes the box in front, not the ground behind it.

A placed model shows at once when you place, move or change it, and moves with the ground while you brush. A deleted
object goes at once; other changes to generated objects show when the roads are built again, as on the map. While the
view is still reading the list of the models of the game, road pieces, bridges and the plants of Náves have their size
already and the others are grey cubes; once that list is there they are boxes of their size, and the shapes of the
buildings and the props follow one by one as their models are read.

While the roads are built again from the start (**Ctrl+R**, **F5**, or new OpenStreetMap data), the map shows no roads
and no generated objects, but the 3D view keeps the boxes of the last build until the new ones are there. Those cannot
be selected meanwhile: a click on one selects nothing, and nothing behind it either. The models you placed can be
selected as always. When the roads are only fitted to a terrain edit, everything stays as it is until the result is
there.

### Placing in 3D

With **Place** (see [Placing models](#placing-models)) the picked model hangs at the pointer, see-through and with a
blue outline, of the size and turned the way it would be placed: its own shape where the view has read it, its box
otherwise; **Alt+wheel** turns it and leaves the camera where it is. A click puts the model exactly where the box is, at
scale 1, and selects it; **Ctrl+Z** takes it away again. A model
that neither the game nor the chosen mods have hangs as the grey 1 m cube.

Where it goes depends on the nearest thing under the pointer:

| Under the pointer | The model |
|---|---|
| The ground, or a road | Stands on the ground there |
| A face that looks up of a building, a bridge, a panel or a prop | Stands on it: its **Height** is *Above the ground by* as many metres as the top is above the ground, and *Shape the ground to fit* is off |
| A wall of one of these, a plant or a grey cube | Stands on the ground behind it |

The status line says *on* and the name of the object when the model will stand on one. A road piece or a junction cannot:
the game lays it on the ground at any height, so it goes on the ground below the top, and the status line says that. The
top is that of the box, which around a gable roof is the ridge and around a railing the handrail: a click there puts the
model on the box there, which on the slope of a roof is in the air. What
stands on the top is the point of the model that stands on the ground elsewhere (the zero of its author), so a
foundation reaches below it in both cases. In the sky, on a wall or a plant with only the
sky behind it, beyond the edge of the map and on a top more than 100 m from the ground nothing hangs, a click places
nothing and the status line says why.

### Moving, turning and scaling in 3D

While **Move** (**G**), **Rotate** (**R**) or **Scale** (**Shift+R**) is the tool, the selected object carries a gizmo:
handles of the same size however far away the object is, drawn over everything else. Drag one by its line or by its
letter:

| Tool | Handles | What a drag does |
|---|---|---|
| **Move** | Arrows **X** (east), **Y** (north) and **Z** (up) | X and Y move the object over the map and it follows the ground there. Z changes its **Height** in real metres, from 100 m under to 100 m over the ground; nearer than 5 cm it stands on the ground again |
| **Rotate** | A ring around each axis | Turns the object by whole degrees. The ring around Z changes the **Yaw** as on the map; the others change **Pitch** and **Roll**, and may change the yaw with them |
| **Scale** | One square | Away from the object grows it, towards it shrinks it, between 0.1 and 10 |

With **Move** you can also drag the object itself: it keeps to the level plane through the point you took, also with
only the sky behind it. Where you look at that point almost level, under 10°, it moves away and back only a little for the
way of the pointer up and down, so that it does not run off. A handle under the pointer lights up and wins over everything behind it: the click selects nothing
and the camera stays still until you let go. The box follows the drag, and the model stands afterwards exactly where the box was. One
drag is one edit and one undo step; **Esc** during the drag leaves the object as it was. When the agent changes the same
object during the drag, the drag ends and the change of the agent stays.

**Shift+X** switches the axes between those of the world and the object's own: **Move** then goes to the right of the
object and forward, still level, and **Rotate** turns about the tilted axes of the object. An arrow that points almost at
you is not shown; turn the camera a little. During a drag the axes do not switch.

An object has only the handles for what it can do, and the status line says why:

- houses and other buildings, road pieces, junctions, bridges and panels always stand upright, so they have only the
  ring around Z; road pieces and junctions lie on the ground, so they have no arrow Z either;
- what the build made (see [Changing what the build made](#changing-what-the-build-made)) can be moved and turned around Z. The
  edit is saved at once, but its box goes back until the roads are built again with **Ctrl+R**, and the next drag starts
  from there: a second move replaces the first one. A move keeps the turn you gave it, and a turn the place. A rock or
  a forest object keeps its lean during the drag; the next build lays it on the ground of its new place;
- in a project whose height scale is 0 there is no arrow Z.

## Finding your way back

The corner of the map top right brings back a whole view of the project.

In the 3D view it is a compass rose of five buttons. **N**, **E**, **S** and **W** stand where the camera goes — **N**
is north of the map, looking south — and the circle with a dot in it looks straight down, north up. A view from a
side looks across the map at 35° down, the view from above at 89°. The button you used last keeps a blue outline
until the camera moves again.

Under the rose, as wide as it, the **Models** button switches the models of the buildings and props, see
[Objects](#objects).

On the map the same corner holds one button, four corners of a frame opening outwards: it shows the whole map, as
**Shift+F** does.

## The road lines on the map

On the Roads level the roads as read from OpenStreetMap are drawn over the built roads, so that you can see where
the build moved a line:

- a thin grey line is a road as OpenStreetMap has it;
- a blue line is a road you changed (its tags, its shape, or a node of it that you moved) or drew; a short tick across each end marks it, so that it is still told
  apart from the grey ones where the colours are hard to see;
- the selected road is a heavier blue line with a small square handle on each of its nodes;
- a dashed light line, with its handles, is the road you are drawing.

A click with the Select tool picks the node under the pointer, or else the road line, within 8 screen pixels (so it
is easier to hit when you zoom in). The properties name the road class and say where it comes from (see below), and
list the built piece under the click below *Built here*. A click on nothing picks nothing.

## The item selector

Every level shows one list of items in the left panel, with the level's own settings or numbers under it. Every
level uses the same list:

- **Search** (**Ctrl+F**) narrows the list by name or group, over the items of the chosen scope. The game's models
  are searched in more places: see [Every model of the game](#every-model-of-the-game).
- Under the search a two-part switch picks the **scope**: the name of the level (for example *Buildings*) shows the
  items that fit the level; *Everything* shows all items, the ones that fit the level first. The choice is
  remembered for each level and kept between sessions; it is not in Settings.
- Each row has a thumbnail, the name, what the item is, and at the right edge its width or length in metres. All
  thumbnails have the same scale (2 px per metre), so a 12 m asphalt road is visibly twice as thick as a 5 m track.
  A line or road piece longer than the 64 px column is cut off; the outline of a model that is too large for the row
  is shrunk until it is seen whole.
- In *Everything*, an item that belongs to another level carries that level's colour chip with its number; the
  level name shows when you rest the pointer on it.
- *Last used* lists the items you picked last in this level.
- Each group has a header with an arrow, its name and how many items it holds, for example *Bridges (5)*. A click on
  the header folds the group or opens it again. A group with more than 12 items (the road pieces, by family) starts
  folded. What you fold or open is remembered for each level and kept between sessions. While the search field has
  text, every group that has a match is open.
- A group with more than one kind of item (road pieces: *Straight*, *Curve*, *End*) has a chip for each kind under its
  header. Click a chip to list only that kind; click it again to list all. The count in the header follows the chips.
  The choice is not kept between sessions.
- Long lists scroll quickly: only the rows in view are drawn. With three groups or more, a thin **index** at the right
  edge of the list shows the first letter of each group (for the groups of models, such as *Buildings: Residential*,
  the letter of the folder); click a letter, or drag along the strip, to jump to that group. The letter of the group
  you are in is highlighted.
- **Tab** puts the keyboard on the list (a bar at its left edge shows it). **Up** and **Down** then move a highlight
  through the items, scrolling it into view, and **Enter** picks the highlighted item as a click does. Anything you
  type goes into the search field, which takes the keyboard. While the list has the keyboard, the letter keys
  of the map (such as W, A, S, D) do not act; Esc and the F keys still do.

Picking an item of another level does not change the level you are working on: you keep the level and use the
item's tool. **Esc** ends it and goes back to Select.

### Mods

The section **Mods** lists the mods whose models the project may use, numbered in load order, with the Workshop id or
folder of each. **↑** and **↓** change the order and **×** takes a mod out. A change is saved to `naves.toml` like the
other settings ([`[[mods]]`](project-file.md#mods)) and the models are read again.

**Add mod** opens the list of the mods on this computer: the Workshop mods you have downloaded, and the folders with an
`addons` folder below the [mods folder](settings.md#models) of your settings. The list is read in the background; type
a name or a Workshop id to narrow it, and click a mod to add it. A mod that is already chosen says *added*. A mod
that a project cannot take says why and cannot be clicked: a chosen folder has the same name (apart from upper and
lower case), its name cannot be stored, or the project has 256 mods already. A mods folder that is not there or cannot
be read is named below the list.

A chosen mod that is not on this computer says **▲ Missing** and why (not subscribed or downloaded, no mods folder set,
or the folder is not there). A mod that is there but gives no models says **▲ Cannot be used** and why: it has no PBO
in its `addons` folder, as while Steam is still downloading it, or it cannot be read. Both have a link to the Workshop
page where there is one, and are listed under **Problems**. The project opens all the same.
**Check again**, there whenever the project has mods, looks once more and reads the models again: after a download has
finished, or after Steam has updated a mod, which is not noticed otherwise. (The MCP server of `naves mcp` reads again
when the project's mods or your settings change; restart it after a mod update.) Models placed from such a mod stay in
`edits/objects.toml` and are listed under Problems, one row per model, with the mods they may come from; on the map
they show as a small square.

The **model browser** has a chip *Mod: name* for each chosen mod that has models; two mods with the same name also show
their id or folder.

### Every model of the game

The Objects level, and *Everything* on any level, list every model of the game, more than ten thousand of them. They
are read from the DayZ game install (the client, not the server; see [External tools](settings.md)) on a background
thread when the project opens and again after the tool paths, the chosen [mods](#mods), the mods folder or the
language change. They need no other tool. The first reading takes
some seconds; after that the indexes are cached in Náves' cache folder and it takes about a second. While it runs, the
list says *Reading the models of the game…*; when it fails, it says why, and where to set the DayZ folder when that is
the cause. When something of the game or of a mod could not be read, a line with the number of problems shows, and
resting the pointer on it lists them. For a damaged file of the game, let Steam check the installed files.

- Under the scope switch a row of **chips** filters the models by category: *All*, *Roads* (the road pieces,
  junctions, bridges and other road models), *Buildings*, *Plants*, *Props*, *Military*, *Water*, *Rail* (each only
  when it has models). The category comes from the folder of the model; a folder that is none of these is in *Props*.
  A model from a mod has the category of its mod (*Mod: name*). One chip is chosen at a time; the choice is kept
  while the window is open. The chips filter models only: the small items of a level, such as the road classes, stay
  at the top.
- The groups are named after the category and the folder, for example *Buildings: Residential*; those of a mod are
  *Mod: name: folder*.
- [Náves' own plant models](vegetation.md) are listed too, in the group *Plants: Náves plants* under the chip *Plants*. They
  come with Náves and need no mod, but are read together with the models of the game, so they are listed only with a
  DayZ install. Use them like any other plant: pick one to put it in the place of a tree or bush, or to place it.
  The build adds their archive to the world when the world uses one. A world with the name `plants` cannot use them: the
  build stops and [says so](troubleshooting.md).
- A row has the in-game name (or, without one, the file name), the class name below it (or the file name) and at the
  right the size as length × width. A mod's model also shows the mod's name in a small box.
- The **search** looks in the class names, the in-game name, the folder names, the file name, the description and the
  tags of each model. Words may come in any order and all must match; case does not count. A hit in the class or file
  name comes first, then the in-game name, the folders and the description. The groups, those of the road pieces and
  those of the other models, stand in the order of their best hit. The chosen chip applies while searching. Road
  pieces, junctions and bridges are also found through their class names.
- Road pieces, junctions and bridges keep their readable names and plan shapes, and are listed once, with their class
  when the game has one.

### The Roads list

The Roads level always shows the list, also in a project without OpenStreetMap files; under it come the state of the
roads (placing, missing tools, errors, the numbers of the last build) or, without an OpenStreetMap file, the hint
*No OpenStreetMap file: draw the roads yourself, or add one to sources.osm.*

- **Road classes** come first: *Roads* (Primary, Secondary, Tertiary, Residential street, Service road, Track grade 1
  to 5) and *Paths* (Footpath, Path). The metres at the right are the width the generator gives the class. Picking a
  class switches to **Draw**.
- When the game's road pieces have been read (this needs the DayZ Server install, see
  [External tools](settings.md)), the list also has the groups *Pieces* (one group for each road family, for example *Pieces, asphalt*, and one for the grey pieces of the 7 m road, *Pieces, narrow asphalt, grey*), *Junctions* and *Bridges* with one row per
  model of the game. A row shows the piece from above at the shared scale, coloured like its road, and says what
  it is: *Straight 12.5 m*, *Curve R 25, 15°* (radius and angle of the turn), *End*, *T junction, asphalt 9 m into
  gravel 6 m*, *Bridge 30 m, 9 m wide*. The second line has the class name of the model, or its file name when the
  game has no class for it or has not been read. The search takes several words in any order
  (*15 curve* finds *Curve R 25, 15°*); every word must match the name, the file name or model path (`.p3d` is optional), the group or the kind, and `\` and `/` count
  alike in paths. A piece is drawn lying along the row, a junction with its side arms up or down. Matches in the name or file name come before matches in the group, and those before matches in the kind. An empty search shows
  everything. A curve that bends by less than a quarter of a degree counts as a straight. Without the tools these groups are
  left out and the panel says which tool is missing.
- Picking a model switches to **Place** and shows its card in the properties: name, size, the levels it fits, and how
  to put it down; see [Placing models](#placing-models).

## Earthwork

Every level but the project ends its panel with the section *Earthwork shapes*, folded until you open it: shapes that change the ground, for fixing what the elevation
data got wrong and for making room. Area shapes: *Pad* (levels the ground), *Cut to a height*, *Fill to a height*,
*Mound*, *Pit*. Line shapes: *Ramp*, *Ditch*, *Embankment*, *Terrace step*. The size at the right edge is the width of
a line shape or the side of the default footprint of an area shape.

Picking a shape switches to **Area** (`V`) or **Line** (`C`); the status line says how to draw it, and the shape is
drawn on the level you are working on (a *Ditch* on the Roads level is a ditch, not a road). **V** and **C** pick the
shape of their kind you used last, and a *Pad* or a *Ditch* before you used one; on the Roads level **C** is its own
Draw, and a shape is drawn there only once it is picked.

- **Area:** click the corners and finish with **Space**, **Enter**, a right click or a double click (at least three
  points; with fewer the status line says *Click at least three points.* and nothing is saved). Drag for a
  rectangle; **Alt+drag** for a circle of 32 points around the point where you pressed.
- **Line:** click the points and finish the same way (at least two points). **Ctrl+Z** or **Backspace** takes the last
  point back, **Esc** drops the line.

A new shape gets defaults: a pad, cut, fill or terrace step is levelled to the ground as the elevation data has it
(offset 0 m); a ramp rises from 0 to 3 m and is 6 m wide; a mound or pit is 2 m high or deep; a ditch is 1 m deep and
2 m wide; an embankment is 2 m high and 6 m wide; a terrace step is 8 m wide; the soft edge is 10 m. Heights and sizes
are real metres. The shape is saved at once to `edits/terrain.toml` and is one undo step. **Shift+V** picks the last
shape again (*No shape used yet.* when there is none), **Shift+R** on the Terrain level picks the ramp.

## Shaping the terrain

The Terrain level has four tools in the rail besides Select: **Brush** (`B`, raises; hold **Shift** as you press the
mouse button to lower), **Smooth** (`R`), **Flatten** (`T`) and **Ramp** (`Shift+R`, the ramp shape of the
[Earthwork](#earthwork) shapes). Over the map the brush is a ring at the pointer: the outer ring is the radius, the dotted
ring inside it is the half of the radius where the brush works at full strength. While you lower, the outer ring is
dashed and the status line says *Lower*.

- **Brush:** drag over the ground to raise it by the strength in metres at the centre of the brush; with Shift held when
  you press the button, to lower it. The strength falls off to nothing at the edge.
- **Smooth:** drag to even out the ground; the strength is the share of the way to the average of the surroundings.
- **Flatten:** drag to pull the ground toward the height it had where you started the drag; the strength is a share.

One drag is one stroke and one undo step, and a click without a drag is a stroke of one point. A stroke is saved at once
to `edits/terrain.toml` with a point about every quarter of the radius. Radius and strength are real metres. **`,`**
and **`.`** make the brush smaller (×0.8) and larger (×1.25), from 0.5 to 500 m; **Ctrl+`,`** and **Ctrl+`.`** make it
weaker and stronger (Raise and Lower 0.01 to 50 m, Smooth and Flatten 1 to 100 %). **Alt** with the wheel changes the
radius, **Ctrl** with the wheel the strength. The keys work only while a brush is the tool; the values are kept in the
[settings](settings.md#map), and the status line shows them, for example *Raise: drag to raise the ground, Shift
lowers. Radius 20 m, 2.0 m (, . and Ctrl+, .)*.

**Ground and Finish.** At the right end of the status line, while a brush or a shape tool is active, the switch **Ground | Finish**
says when the next stroke or shape applies. *Ground* corrects the ground the roads are fitted on; the roads do not change
it. *Finish* shapes the finished terrain after the roads. The switch is not saved: Náves starts on Ground.

## Painting the ground

Level 2, **Ground**, has two brushes and an Area tool besides Select. They paint `edits/ground.toml`, and the build
applies them the way it shows them here: after the lots and the paths, before the road beds. Painted ground is what the
client shows, so it is how a tarmac yard, a sand strip or a soft edge between two classes is made.

- **Paint** (`B`): drag over the map to paint the class the selector shows, and the edge the settings say. **Shift**
  while you press the button erases instead: the class and the edge go back to what the map decided, so a wrongly
  painted patch disappears and follows the sources again.
- **Edge** (`R`, *Soften an edge*): the same brush with the class left alone. Drag to set how soft the edge between two
  classes is, from a hard edge to 32 m; **Shift** erases as with Paint: the class and the edge go back to what the
  map decided.

One drag is one stroke and one undo step, and a click without a drag is a stroke of one point. A stroke is saved at
once, and the map's ground is decided again from it. **`,`** and **`.`** (and **Alt** with the wheel) make the brush
smaller and larger, from 0.5 to 500 m; the size is the ground brush's own, apart from the [terrain brushes'](settings.md#map).
The status line says what the brush paints, for example *Paint: drag to paint grass, Shift erases. Radius 4 m (, . and
Alt+wheel)*, and *Edge: drag to set the edge to a hard edge, Shift erases.*

The *Items* section lists **Automatic** and every ground class ([Ground](ground.md) says what gives each class), each
with the colour the map and the legend give it. Picking one switches to Paint and is the class the brush paints, for
every project to come; *Automatic* is the eraser, for a drag without Shift.

**Area** (`V`) fills a ring with the class and the edge the settings say: the same class the selector shows, and the
edge with the same switch the brushes use. A drag makes a rectangle, **Alt+drag** a circle, and clicks make the corners
of a ring of your own which **Space**, **Enter**, a right click or a double click closes. One area is one undo step and
is saved at once, as a stroke is; with fewer than three points nothing is saved and the status line says so. **Shift**
at the first click, or at the end of a drag, erases as with the brushes: the area puts back the class and the edge the
map decided.
**V** on this level is the ground Area, not an [earthwork](#earthwork) shape, and **Shift+V** still picks the last
earthwork shape again.

While the Ground level is active, every edit is drawn on the map: each area as the outline of its ring, each stroke
as the width the brush swept, in the quiet ink the roads' source lines use, and the selected area in the accent colour.

**Selecting an area.** With Select (**Esc** goes back to it) a click inside a painted area selects it; where areas
overlap the last one painted wins, and a click outside every area reads the ground class as before. The section
*Selected* under the stack then has the area's **Class** — a class, *Automatic* to put back what the map decided, or
*Keep as it is* — its **Soft edge** — *Keep*, *Set width* (hard at 0 m, soft at 32 m) or *Project's width* — and
**Delete area**. Each change is one undo step, and **X** or **Delete** takes the selected area away. Strokes are not
selectable: take them back with **Ctrl+Z** or paint over them.

## Placing models

Level 7, **Objects**, puts any model of the game on the map: houses, plants, props, road pieces, junctions, bridges
and more. The list is [every model of the game](#every-model-of-the-game), with the road pieces of the Roads list in
their groups. The models need the DayZ game install, the road pieces the DayZ Server install (see
[External tools](settings.md)), and the panel says what is missing.

- Pick a model in the list: the tool becomes **Place** and a dotted outline follows the pointer, turned the way the
  model would stand. **Click** puts it down where the pointer is, on the ground, at scale 1. The status line says what
  the next click places and how it is turned; beyond the edge of the map a click places nothing. Place stays the tool, so the next click puts another one down; **Esc**
  goes back to Select. In the 3D view the model hangs as a see-through box or model and can stand on other objects
  (see [Placing in 3D](#placing-in-3d)).
- **Alt+wheel** turns what Place would put down by 15°, **Shift+Alt+wheel** by 1°.
- **R** (**Rotate**): press on the selected model, drag around it, let go; the turn is a whole degree and one undo
  step. **Shift+R** (**Scale**): drag away from the model to grow it, towards it to shrink; the scale stays between
  0.1 and 10, and one drag is one step.
- **G** (**Move**): with a model selected, drag it where it should stand.
- In the 3D view these three have handles, and a model can be raised, pitched and rolled too (see
  [Moving, turning and scaling in 3D](#moving-turning-and-scaling-in-3d)).
- **Shift+G** lays the selected model along the ground under its footprint: it sets the pitch and the roll and keeps the
  yaw, on the map and in the 3D view. It takes the ground that the view shows at that moment; press it again when a
  stroke or the fitted roads change the ground later. Houses and other buildings, road pieces, junctions, bridges and
  panels always stand upright and stay as they are. The build does not level the ground under a house you place: on a
  slope, do that with an [earthwork shape](#earthwork).
- A plant that you place by hand, one of [Náves' own](vegetation.md) too, stands upright: it is not leaned with the
  slope as the generated plants of Náves are. Use **Shift+G**, or pitch and roll.
- **Ctrl+G** puts a copy 5 m east of the selected model and selects the copy. **X** or **Delete** takes the selected
  model away together with the earthwork the build made for it.
- A model is drawn as its footprint from the catalogue — the plan outline the list shows, or for a model that is not a
  road part the visible box of the model around its origin, which is the point the build puts on the ground and need
  not be in the middle of the box (nor of the outline of a piece of track) — turned the way the build
  turns it, with a short bar from its centre towards its front. The selected one is in the accent colour, heavier, with
  a small square at its origin. A model the catalogue has no size for is a small square at its origin. A model keeps the
  size the game gives it, times its own scale: the project's horizontal scale says how big the map is, not how big the
  models are.

A click picks a placed model inside its footprint, or within the usual 8 screen pixels of its origin. The models are
saved at once to `edits/objects.toml` in latitude and longitude, and every gesture is one undo step (see
[Edits, undo and redo](#edits-undo-and-redo)).

Under the stack, the properties of a selected model have its name, the model path, **Yaw**, **Pitch** (positive is
nose up), **Roll** (positive is right side down), **Scale**, **Height** (*On the ground*, or *Above the ground by* so
many metres), **Shape the ground to fit** and **Delete**. What always stands upright, such as a house, has no pitch
and roll. The switch is on for a road piece until you turn it off: the build levels a pad under its footprint. Other
models stand on the ground as it is; the switch can be turned on for a bridge or a rail part. For a house, a prop and
any other model without an outline in the road catalogue it is off and cannot be used: shape the ground under such a
model with an [earthwork shape](#earthwork).

Road pieces, junctions, bridges and panels fit the Objects level and the Roads level; other models fit Objects.
Picking one on the Roads level puts **Place** on the rail and keeps the level's own keys (**T** stays *Join*); the
model then turns with **Alt+wheel** or in its properties.

## Changing what the build made

The objects the build placed — road pieces, junctions, bridge parts, the water with its [pipes and slabs](water.md#crossings), the poles and towers of the
[power lines](power-lines.md#editing-poles-and-towers) (once that stage is switched on), the
[forest objects](vegetation.md#forest-objects) and the [buildings](buildings.md) of OpenStreetMap (once that stage is
switched on too) — are the build's, not yours, so they are
edited where they are instead of being deleted: an edit follows its object when the roads are placed again. They are there
once the roads are built; until then the Objects level has only the models you placed and says so.

- A click on the Objects level picks a model you placed first, then a piece the build placed: the nearest one whose
  footprint is under the pointer, or whose origin is within the usual 8 screen pixels.
- **G** moves it: press on it, drag, let go. In the 3D view **R** turns it around the vertical too, where it stands (see
  [Moving, turning and scaling in 3D](#moving-turning-and-scaling-in-3d)); a power pole you turned no longer turns with
  its lines. **X** (or **Delete**) takes it away. Each gesture is one edit, saved at once to `edits/objects.toml`, and
  one undo step.
- A forest object says *Placed in the forest*, or *From OpenStreetMap way/70* (the element it was mapped as).
- A [building](buildings.md) says *Building from OpenStreetMap way 123*, or `relation 123` for one mapped as a
  relation. A palace is several models of ONE building: a click on any of its parts picks the whole building, and while
  it is selected or taken away every part of it is outlined. The edit is the one of its first part, which is the one the
  build applies.
- A [rock](vegetation.md#rocks) is not on the Objects list: it has a mark like a tree
  (its model in the 3D view), drawn and picked only where the trees are shown, and says *Placed as a big rock* or *Placed as a stone*.
- The properties name the model, the road stretch the build made it for, and **Replace with the picked model**: pick a
  model in the list and press it. **Reset** drops the edit and the build generates the object again. An object has one
  edit, so a replaced one is neither moved nor turned; the status line says so.
- On the map a piece you changed carries the same tick across both of its ends as a road you changed, and one you took
  away stays visible as a dashed grey outline where it was, so that you can see what you took away. The selected one is
  drawn in the accent colour with a small square at its middle.

## Buildings the build did not place

Under *Placed models*, the section **Buildings not placed** lists the buildings of OpenStreetMap that the build did not
place, with how many there are beside its title. Only a build that has buildings has it; the section is closed at the
start, and [Buildings](buildings.md) says why the build leaves one out.

- The buildings are grouped by why they do not stand, in this order: *No room*, *Ground too steep*, *No model of this
  kind*, *Left out by the density* and *In villages and towns, not built yet*, each with how many buildings it holds. A
  group with no building in it is left out. A click on the row of a group folds it or opens it again; the villages and
  towns are closed at the start, since a map of a town has thousands of them, and only the rows in view are drawn.
- A row says the name of the building, or what it is when OpenStreetMap has no name for it, and under it what kind of
  building it is (when it has a name) and its element: *way 123*, or *relation 123*. A click on the text of a row shows
  the place of the building on the map and keeps the level you are on.
- **Bring back** asks the build for the building: it is one wish in `edits/objects.toml` (see
  [Why a building is missing](buildings.md#why-a-building-is-missing-and-how-to-get-it-back)), saved at once and one undo
  step. A building that is asked for says *Wanted* and its button is **Undo**, which takes the wish out of the file again.
  A wish that the generation shown did not read — it was made after the roads were generated — is announced by a line
  at the top of the section: wanted buildings are placed when the roads are generated again (**Ctrl+R**).
- A building of a kind that no model of the game fits has a **Bring back** that is greyed out: a wish does not help it,
  and the tooltip says so.
- A building that was asked for and placed nowhere all the same stays in its group and says *Wanted, still no room*, or
  the words of its own reason.

## Replacing a bridge

A bridge is replaced as a whole, not piece by piece: on the Roads level **Alt+click** a bridge and its span — the run
of bridge parts between its two ends — is picked, with the status line saying *Pick a bridge in the list to replace this
one.* The source road under the click is still what a plain click picks.

- Picking a bridge model in the list replaces the span at once, with one edit: the entry in `edits/objects.toml` holds
  the middle of the span and the OpenStreetMap ways it was made from, so that the next build finds the same bridge.
  Picking another bridge model replaces the replacement. A model that is not one of the catalogue's bridges leaves the
  span as it is.
- The properties name the span (*Concrete panels, 42 m*) and the model that replaced it, with the height offset above
  the deck in real metres, **Shape the ground to fit** and **Reset**. The model is laid at its own size and is never
  stretched to the span, so a model that is longer than the span reaches into the ground at its ends. Each change is one
  edit, so one undo step; **Reset** takes the replacement away and the bridge is built as generated.
- On the map a replaced span is outlined with the ticks of an edited road, and the selected one in the accent colour.

## Editing road lines

The Roads level has five tools in the rail, and **X** (or **Delete**) for the selection. Every gesture is one
saved edit that **Ctrl+Z** takes back in one step. A click that finds nothing to work on changes nothing. **Esc**
drops what a tool holds (a line, a drag, a first click) and, with nothing held, goes back to Select.

| Tool | Key | What it does |
|---|---|---|
| Move | **G** | Press the left button on a node, drag, release: the node moves (a right drag does nothing). **Esc** during the drag leaves it where it was. |
| Draw | **C** | Each click adds a point; a click on a node of a road joins that node. **Space**, **Enter**, a right click or a double click ends the line (it needs two points). **Ctrl+Z** or **Backspace** takes the last point back and saves nothing. **Esc** discards the line. The line gets the class you picked in the list, *Residential street* if you picked none. |
| Cut | **R** | Click a node inside a road: the road ends there and a new road with the same tags starts there. |
| Join | **T** | Click the end of one road, then the end of another. With the same tags they become one road; with other tags the end of the second road moves to the end of the first, and both stay. |
| Bridge | **Shift+T** | Click two nodes of a road: the part between them becomes a bridge (`bridge=yes`, `layer=1`). A click on a road that is a bridge makes it a plain road again. |
| Delete | **X**, **Delete** | Deletes the selected road, or takes the selected node out of a road you drew. A node from OpenStreetMap is only moved, never deleted. |

![The Roads level: the item list in Everything scope, the rail, a road drawn by you selected, and its properties](images/roads-editing.png)

With Move, Cut, Join or Bridge the nodes of the road under the pointer show as small square handles (Join shows
the two ends), so you can see where to click.

Where roads meet at a node, a click on that node works with the road the tool can use: Cut takes the road that
passes through the node, Join the roads that end there (two roads that already touch are joined by clicking the
shared node twice).

The status line names the tool and the key it needs. When you picked a road class while another level is active, the
Roads tools join the rail until **Esc**, and a line you draw shows on that level too.

### Selecting and changing a shape

Every shape is drawn on the map on every level, with no fill: an area as a thin ring, a line shape as its two edges,
and the soft edge outside as a dotted line. A shape of the *Finish* stage has dashed outlines, so ground and finish can
be told apart without colour. The selected shape has a heavier outline in the accent colour and a square handle at
each point.

- On the **Terrain** level a click inside an area, or on the width of a line shape, selects the shape before it reads
  the ground there.
- On the other levels a click selects a shape only within a few pixels of its outline, and only when the level has
  nothing of its own there: on the Roads level a road you click wins over a shape that crosses it.
- **X** or **Delete** deletes the selected shape (one undo step).
- **G** (Move) with a shape selected: press on one of its points, drag and let go. The point moves; the rest stays.
  It is one edit, and a press away from every point moves nothing.

The properties on the right show what the shape serves (*Earthwork only*, or *Shapes the ground for way u3* for a shape
that belongs to a road and goes with it), the heights, the width of a line shape, the soft edge and when it applies
(*Ground* or *Finish*), and **Delete shape**. A height is a number in real metres and is measured *Height above the
ground here* (relative to the elevation data) or *Height above sea level*. Every change is one edit, so one undo step;
dragging a number is one edit, made when you let go.

## The properties of a road

Select a road or one of its nodes and the properties on the right show the road and let you change it. Each change
is one saved edit, taken back with **Ctrl+Z**.

| Property | What it does |
|---|---|
| Class | The kind of road. Changing it replaces the `highway` and `tracktype` tags and keeps the others (surface, name, ...). A road of another kind shows *Other: highway=...*. |
| Surface | asphalt, paved, gravel, compacted, dirt, grass, or *—* to remove the tag. |
| Bridge | Sets `bridge=yes` (and `layer=1` when the road has no layer); unticking removes `bridge` and `layer`, as the Bridge tool does on a bridge. |
| Layer | -5 to 5, the `layer` tag; 0 removes it. Dragging the value is one edit, made when you let go. |
| Keep as drawn | `naves:keep`. Unticked, it is written as `naves:keep=no`. |
| Let road planning route it | `naves:plan=yes`; unticked, the tag is removed. |
| Shape the ground to fit | Ticked by default. Unticked, the tag `naves:earthwork=no` is written and no cut, embankment or other earthwork is made for this road; ticking it removes the tag. |

The second line, under the title, says where the road comes from: *OSM way 8421, unchanged*, *OSM way 8421, edited by you* or *Drawn by
you*. For an edited OpenStreetMap road, **Reset to OSM** removes the edit and puts the nodes of the road you moved back, so the road is as OpenStreetMap has it (a node that another road you edited lists stays where it is);
**Ctrl+Z** brings the edit back.

## Edits, undo and redo

Edits to the road lines are written to `edits/ways.toml` at once; there is no Save button. If the file cannot be
written, the edit is not made and the log says why. **Ctrl+Z** takes back the last edit and **Ctrl+Shift+Z** does it
again; the last 100 edits can be undone while the project is open and its map data is not read again (a change of the
elevation or OpenStreetMap files in the project starts the history anew). After an edit the status line adds, after the name of the tool, *● Edited: press
Ctrl+R to rebuild.* **Ctrl+R** (or **F5**) builds the roads again from the saved edits. A project without
OpenStreetMap files shows the roads of its edits.

The road edits and the terrain edits (`edits/terrain.toml`) are one history: an edit that changes both (deleting a
road also deletes the earthwork shapes attached to it) is one step, and **Ctrl+Z** brings both back. If you change
`edits/ways.toml` or `edits/terrain.toml` with another program while the project is open, the next edit that would
write that file is refused (the problems list names the file) and Náves reads the files again; nothing you did
outside is overwritten. A terrain edit shows on the map as soon as the heights are recomputed; the roads are then fitted
to it again in the background, and the roads layer keeps the old ones until the new ones are there.

## The agent chat (side panel)

**Ctrl+E**, or the **Agent** toggle at the right end of the dock left of **Settings**, opens the chat with the
agent of [Settings → Agent](settings.md#agent): a side panel at the outer edge of the window, right of the stack by
default, in which you talk about the map. The **×** in its header closes it again and the **↔** moves it to the
other side. Open or closed, the side and the width you drag are kept; the panel is 320 px to half the window wide,
and the text in it is held to about 70 characters. Closed, the map gets the width back and a running turn goes on.

In a window where the map would get less than 360 px, the chat takes the place of the panel of its side instead of
standing beside it, and that place gets the tabs **Layers** and **Agent** (right) or **Level** and **Agent** (left).

The agent is a program you chose and **it runs with your rights**: Náves does not sandbox it. It starts with your
first message, not when the panel opens. See [the agent chat](agent.md).

## Settings

The **Settings** button at the right end of the dock (or **F2**) opens the [settings](settings.md): keyboard shortcuts, the map, the paths of the external tools, the mods folder and language of the models and the connection for agents. They apply to every project. With **Agent** switched on, an MCP client can read the project, move the view and edit roads in this window; see [MCP server](mcp.md#in-the-editor).

## The dock (bottom)

The dock has the tabs **Build** and **Problems**. On a low window it folds to its tab row.

**Build** runs the same build as [`naves build`](cli.md) in the background (also with **Ctrl+B**). The log shows
the steps as they happen; when the build succeeds the last lines give the mod and mission folders, and when it
fails they give the reason (a missing tool is named together with the variable to set, see
[Installation](installation.md)). The button is disabled while a build is running or while the settings hold an
invalid value.

**Problems** lists what is wrong: the warnings and the error of the last build, the warnings about the map in the editor
(for example why it has no plants), the notes of the imagery merge,
a missing mod and a placed model that neither the game nor a chosen mod has,
a setting that was not saved, and a level that could not be generated (a terrain that cannot be read, roads and
objects that could not be generated, for example because the DayZ tools are missing); those last ones are listed
on every level. They stay in the build log too. The tab says how many there are ("Problems 3");
with none it says "No problems". The list follows the level you are in, and the box **All** shows every level.
A row that has a position takes the map there when you click it. **F8** goes to the next problem and
**Shift+F8** to the previous one, wrapping around. The box *Problems on the map* in the section *Base map* on the
right switches the red diamonds on the map on and off.
