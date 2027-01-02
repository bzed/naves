<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Troubleshooting

## Missing tools

**`Steam not found; set STEAM_ROOT`**
Náves did not find a Steam folder. Set `STEAM_ROOT` to the folder that contains `steamapps/`.

**`DayZ Tools not found; set DAYZ_TOOLS`**
Install *DayZ Tools* from the Tools section of your Steam library, or set `DAYZ_TOOLS` to its folder
(the one that contains `Bin/Binarize`).

**`Proton not found; set PROTON`**
Install *Proton Hotfix* (or Proton Experimental) from Steam, or set `PROTON` to a `proton` script.

**`Proton: the path in the settings does not exist: ...`**
The tool is named at the start (here Proton). A path in the `[tools]` table of your `settings.toml` (see [Installation](installation.md#external-tools)) leads
nowhere. Correct it, or remove the line; an environment variable overrides the settings.

**`warning: the settings file is damaged and is ignored`**
`settings.toml` is not valid TOML or has a value of the wrong type. The message names the line. Náves does not
change the file; fix it or delete it.

## Binarize

**`binarize failed (exit N); log: ...; sandbox kept at ...`**
`binarize.exe` stopped with an error. Read the log named in the message; it is binarize's own output.
The sandbox folder is kept so that you can look at it, and is safe to delete.

**`binarize produced no OPRW world`**
The tool exited without an error but no world file came out. The log usually says which texture or
material it could not read.

**`binarize did not finish within N s`**
The run took longer than `NAVES_BINARIZE_TIMEOUT` (default 1800 s) and was stopped. Raise the limit for a
large map. The sandbox is kept.

**`not a valid prefix` / `not a valid world name`**
The world name or its prefix contains characters other than letters, digits and `_`. The `world` field in
`naves.toml` must match `^[a-z][a-z0-9_]*$`.

## Imagery

**`<file>: ... EPSG:<code> is not supported`**
Náves reads imagery in EPSG:4326, UTM (326xx, 327xx, ETRS89 258xx) and EPSG:3857. Convert the file with the
command the message gives: `gdalwarp -t_srs EPSG:<the UTM code of the map> in.tif out.tif`.

**`... bits per sample, not 8`** or **`it has 1 band(s), RGB needs 3`**
Imagery must be 8 bit with three colour bands (a fourth band is read as alpha). Convert with
`gdal_translate -ot Byte -scale in.tif out.tif`; separate band files need `gdal_merge.py -separate` first.

**`cannot decode GeoTIFF`** for a file with JPEG compression
Convert it with `gdal_translate -co COMPRESS=DEFLATE in.tif out.tif`.

**`the map needs a window of ... pixels`**
The file is much sharper than the map and has no overviews to read from. Add them with
`gdaladdo -r average in.tif 2 4 8 16 32`.

**`https://...: ...` when fetching**
A request failed. Náves tries three times with growing pauses and then reports the address and the reason. Check the
network and proxy variables (`https_proxy`, `no_proxy`). Only `https://` addresses are used, and a certificate that
the system or the bundled list does not trust is an error, not a warning.

**`... the service answered something that is not an image`**
The service sent an error page instead of a picture (the first words of it are in the message), for example because the
request was too large or the area is outside the service. Try another source (`naves imagery list`).

**`... this source has nothing for this area`**
Every pixel of the answer is empty or blank: the map lies outside the area the service covers.

**`<file>: the file is missing`**
A file listed in `sources.imagery` is not in the project folder, for example because a project was copied without its
`imagery` folder. When the name is one that `naves imagery fetch` writes, the message gives the command to get it
again; otherwise copy the file back or take it off the list. The editor shows the map without the satellite base
and says at the top of the map which file it could not read; the Problems tab lists it as well.

**`overlaps no other image, its colours are not matched`**
A file touches the map but does not overlap any other image, so there is nothing to match its colours to. It is used
as it is. Add a file that covers both, or accept the step in colour.

## OpenStreetMap data

**``the project has no copy of the OpenStreetMap data yet; run `naves osm import` once ...``**
`[sources] osm` lists extracts but the project has no `osm/copy.osm.pbf` yet. Builds, the GUI and the MCP server read
only the project's own copy, never the extracts. Run `naves osm import <project>` once; it needs the extracts the
list names. This is also what an older project needs after updating Náves.

**``the map's area left the imported OpenStreetMap area (not covered: latitude ... to ..., longitude ... to ...); run `naves osm import` to add it``**
The map was moved or made larger after the import, so part of it is outside the area the copy covers (the map and
1 km on every side at import time). The message gives the box that is missing. Run `naves osm import <project>`
again: it reads the missing part from the extracts in `sources.osm` and keeps what the copy has. If the extracts do
not cover the new area, add one that does to `sources.osm` and run `naves osm import --refresh`.

**``another import of this project is running (osm/.import.lock) ...``**
An import (from the command line, the editor or an agent) is running, or one died and left its lock file. Wait for
the running one to end. If none runs, delete `osm/.import.lock`; an import also takes over a lock
whose import is not running any more (on Linux at once, elsewhere once the lock is older than an hour).

**``the extracts do not cover the whole area to import ...``** (a warning of the import)
The headers of the extracts in `sources.osm` together do not contain the area the import reads (the map and a margin
around it), so the copy has no data where no extract reaches. Add an extract that covers the rest and run `naves osm import --refresh`.

**`osm_source_changed` (information)**
An extract listed in `sources.osm` is not the file the copy was imported from (its SHA-256 differs). The map still
uses the copy, so nothing is wrong; run `naves osm import --refresh` if the change should come in. Only the build
reports it, not the GUI or the MCP tools.

**`osm_sources_changed` (information)**
The list in `sources.osm` is not the list of extracts the copy was imported from: one was added or one was removed.
The map still uses the copy. Run `naves osm import --refresh` to bring a new extract in (a plain import reads only
what a moved or larger map needs, not a new file), or to rebuild the copy from the list as it is now. Only the build
reports it, not the GUI or the MCP tools.

## Railways

The railways of the OpenStreetMap copy are built with the roads ([getting-started](getting-started.md#railways) says
what is built and what stands beside the track); these are the findings they report.

### Known limits

These are open while the corridor work runs
(`docs/superpowers/specs/2026-12-13-rail-road-corridor-design.md`, section 10), and a build tells each where it hits:

- **No turnouts on a map scaled 1:2** (ruling R32): at a horizontal scale of 1:2 a station yard's track spacing is
  halved while the turnout pieces keep their size, so no turnout fits and a switch stays plain track
  (`rail_switch_plain`). A yard widened by hand or a map at 1:1 gives the turnouts room.
- **The narrow-gauge fallback** (spec 5.2): a narrow-gauge line the small set cannot follow falls back to the standard
  pieces. Over a level crossing that looked wrong in the game check (the two sets stand at different heights), so there
  the pieces that would stand on the road are left out instead (`rail_piece_on_road`).
- **The grid height solve can leave a step at a level crossing:** up to 0.13 m at the two crossings of the
  Berchtesgaden example, reported as `rail_level_crossing_step` (the joint solve holds them).
- **Rail bridges are not laid in the grid height solve:** their decks follow the bridge fit only. Rows for them raised
  the grid's max grade from 0.04 to 2.74 and added two `rail_grade` findings at a bridge end, so they stay out until
  that is fixed (results note, open item 6).
- **Track stands on a road where the road does not give way:** the road is not moved yet (the corridor step moves it),
  so a main line can keep its ballast on a road over long runs; a piece whose centre line runs inside a road's surface
  is left out and told (`rail_piece_on_road`), and a run longer than three pieces is kept and reported with its metres.

### The findings

**`rail_gap` (warning)**
A railway stretch that no set of track pieces can follow: a curve tighter than the pieces turn, or a line that the
pieces cannot follow within 1 m. The stretch gets no track pieces and the build goes on; the message names what each
set that was tried did (a narrow-gauge line tries the small set and then the standard one, a standard-gauge spur or
industrial line the standard set and then the small one). The position is the start of the stretch. The same finding says
that a stretch ends more than 2 cm from its line (the sums of the pieces do not reach it), that a stretch cannot continue
the track before it (it starts again on its own line, at the foot of where that track ends, never under the bridge or inside
the turnout before it; `rail_kink` tells the heading change), that a bridge falls
short of its line, that the heading changes by more than 20 degrees where a stretch starts after another (no piece turns
that sharply within the tolerance, so the second stretch starts again on its own line; this is one finding, not a
`rail_kink` as well), and that pieces or objects that would stand beyond the edge of the map are not placed. Change the
data (OpenStreetMap) so that the curve is wider, or accept the gap. Only the build reports it, not the GUI or the MCP
tools.

**`rail_stretch_lost` (warning)**
A railway stretch that carried track when the build first fitted the railway, and of which nothing is laid when the track
is fitted again after bridge spans were cut into the lines (a railway over a road it has no bridge over, an abandoned line
in water). The second fit keeps the lines the first one chose and does not widen them again; where the track before a
stretch now ends elsewhere and the chosen line cannot be followed from there, the fit falls back to the widened curves of
the line of OpenStreetMap (of the chosen line itself for a part a bridge span cut out of a stretch, or a stretch whose
ends the corridor step moved). Only if that fails too is the stretch left out, with its `rail_gap` saying why and this
finding saying that track was there before. Each part of a cut stretch is told on its own, and a part lost when the track
was fitted again after a first cut is told even when the track is fitted once more after it. The message names the
stretch (or part, `<id>/after0`) and its length; the position is the middle of its line.
Only the build reports it, not the GUI or the MCP tools.

**`rail_kink` (warning)**
The track changes heading by more than 1 degree where two stretches of a line meet. The pieces of a line join pose to
pose, so this only happens where a stretch could not continue the track before it and started again from its own first
point (the join is then also a `rail_gap` when the two ends are more than 2 cm apart). A corner of more than 20 degrees
in the data is reported once, as a `rail_gap`. The message names the stretch and
the heading change. A switch (three or more stretches at a node) is no kink; the stretches there start on their own, or at
the ports of a turnout. Smooth the
line in the data. Only the build reports it, not the GUI or the MCP tools.

**`rail_switch_plain` (warning)**
Three railway stretches meet at a node (a switch), but no turnout was laid there, so the three stretches stay plain
track: the track that arrives goes on through the switch as one line, and the diverging stretch starts at its own first point.
The message says why: the diverging stretch leaves at an angle far from the turnout's, a stretch is shorter than the
turnout it would have to give up (25 m), the line after the switch cannot be fitted from the turnout's through port or
the diverging line from its branch end (the data bends away from a straight turnout by more than the pieces can follow),
or the track set has no turnout of that hand. Nothing is broken; tidy the switch in the data (a longer stretch, the
branch at about 8 degrees) if a turnout should stand there. A yard on a scaled map may hold no turnout at all: the turnouts of the
game are full size, but a map scaled down (1:2) halves the spacing of the yard tracks, so the stretches are too short and too close
together for a turnout, and every switch there stays plain and is reported here. That is accepted: the build does not bend the
turnout or relax its limits to get one in. Only the build reports it, not the GUI or the MCP tools.

**`rail_point_lost` (warning)**
A signal, buffer stop, station, halt or stop of OpenStreetMap lies on a railway line that was moved (away from a road, or
widened in a curve) so far that its moved line is more than 16 m from the node (the 8 m a line is moved from a road and 8 m
for a widened curve). The point is not made; the message gives the node and how far the moved line lies. Nothing else
changes. Only the build reports it, not the GUI or the MCP tools.

**`corridor_exception` (warning)**
A run where a road and a railway (or a channel) still lack the room they need between them, and the corridor step knows
why (a channel is a river, stream or creek): a bridge, a tunnel, a level crossing, a way kept as it is drawn, a lot, a roundabout, the map's edge, a road that lies
between two lines with no room on either side, a road that has been moved as far as the 20 m it may be, a minor road that
cannot be cut out without splitting the road network, a railway fit that cannot follow the line it would be moved to, a
platform of a station, a lake or a river drawn as an area that lies beside the line, a waterfall, weir, dam, lock gate,
ford or culvert that holds the water, or a stream or river that has been moved as far as it may be (10 m for a stream or
creek, 6 m for a river). A run can also name a place where moving further would tie the line
into a knot, or would make a road's detour longer than what the move removes, or where a river or stream would be taken
into another one, off the map or across itself. A move as far as its limit and a detour are named only for a line moved away
from the other one. A hold is also named beside the place it holds, as far as the line's tightest bend keeps it from
leaving it: a line cannot turn away from a held place at once. The message names both lines, the place, how long the run is, how many metres of the room are
missing, the cause in words, the id of what holds the line and what to do about it. Where track stands on the road of the
run, the message adds how many pieces of track (and how many metres) stand on that road: a cause explains why the room is
missing, not that the track lies on a road. Where the
line is a way you made by hand, `naves:keep=yes` is cleared in the editor or in the project's `edits/ways.toml` (it is no
OpenStreetMap tag: an OSM tag never reaches the build); otherwise move the road in the editor. A cause explains the part of the run it covers and no more: the deck of a bridge with
the 25 m that lead up to it, the ten metres each side of a crossing, the whole length of a way kept as it is drawn, and as
far as the run of the other side reaches where the line is squeezed between two. The rest of the run is a run no cause
explains, so one pair may give a `corridor_exception` over the part that is held and a `road_rail_conflict` beside it.
On a map with water each cause is looked for along the whole of every run, so that a move as far as its limit, or a
hold, is named in every run it reaches and only over that part. A
run the step cannot explain is a `road_rail_conflict` instead, and that is a defect. Only the build reports it, not the GUI or the MCP tools.
The same rule names two places beside water. A road stands more than 2 m above what the slope to
the bank of the river or stream beside it takes: it was not brought down further, to keep the road drivable (one finding
for each road stretch, at its worst place; the joint height solve only). A railway stands more than 1 m above that: a
track's height is not changed for water (one for each stretch).

**`road_water_conflict` (warning)**, **`rail_water_conflict` (warning)**
A road (or a railway) still lacks room to the channel of a river, stream or creek after the
corridor step, and no cause is known for it. The message names the road or railway stretch, the water, how many metres of
room are missing and over what length. The step moves whichever of the two is cheaper to move and shares the shortfall
with the other, so a run can stay short simply because moving further costs more than it gains; a road held by the step
itself near that place (to keep it out of water, or from a detour) is also listed here. A river drawn as an area is never
moved: where it lacks the room of a bed beside the finished roads, tracks and lots, `road_water_conflict` tells the river, over
how many metres and the first place. Move one of the two lines in the editor. Only the
build reports them, not the GUI or the MCP tools.

**`corridor_road_dropped` (information)**
A minor road — a track of mud or gravel, a `highway=service` road, or one no vehicle has to drive, never one whose surface
OpenStreetMap tags as asphalt — lay with its surface in the bed of a railway or in a channel over 30 m or more, and the
corridor step cut that part out of the road network instead of moving it: a road that cannot be got out of a bed (a
channel 46 m wide needs more room than the 20 m a road may be moved) is no road of the map any more. The message gives the
stretch, the bed it lay in, how many metres were cut out and where along its line, and what is left of it ends as dead
ends, each with an end cap that keeps its room from the bed; where the room of the two caps takes the whole line, the whole
stretch is cut out. Only a cut that would split the road network is refused — that road stays where it is and is a
`corridor_exception` with the cause `WouldSplitNetwork` — and no cut is made on a line that is held (a bridge, a lot,
`naves:keep=yes`). The step has no data about the building entries of a road yet, so a village's or a farm's only way in
is not protected: a cut can leave it without one.
Move the road out of the bed in the editor if you want to keep it. Only the build reports it, not the GUI or the MCP tools.

**`corridor_in_water` (warning)**
A road or railway that the corridor step moved to make room still stands in a lake, pond or river drawn as an area after the
step held the part that would go in and solved again. Water areas never move, so the step does not put a line into one:
where it still stands in one, the room it was made for is not made. The same finding names a river
or stream that the move still takes into a water area, into another river or stream, off the map or across itself. The
message gives the line, what it does and the place. Move the line in the editor. Only the build reports it, not the GUI or the MCP tools.

**`corridor_knot` (warning)**
A road or railway that the corridor step moved to make room is still tied into a knot after the step held the part around it
and solved again: the line turns back on itself within a few metres (more than 225 degrees in 8 m) where its drawing does
not, usually because one leg of a hairpin was pushed onto the other. No road piece follows a knot, so the placement may run
the road off its line there, even onto a bridge or into water. The message gives the stretch, the place and how far the
line turns. Move the road in the editor (or tag it `naves:keep=yes`). Only the build reports it, not the GUI or the MCP
tools.

**`corridor_earthwork_large` (warning)**
A road stretch that the corridor step moved needs a cut or fill of more than 6 m where it now lies, because the ground
under it is far from the height its profile can take. That is where a move was the wrong answer: move the road back in the
editor, or give the railway the room another way. The message gives the stretch, how far it was moved and how deep the cut
or how high the fill is. The same rule names a river or stream that was moved aside and whose
channel is then cut more than 6 m under the original ground where it was moved (at least 1 m from where it is drawn), at
the deepest such place; the message gives how far it lies from its drawn line there. A deep cut where the water stayed is
the work of its levels and is not told.
A railway's own earthwork is `rail_earthwork_large` (10 m). Only the build reports it, not the GUI
or the MCP tools.

**`rail_piece_on_road` (warning)**
A piece of track would stand on a road, outside a level crossing (its centre line runs inside the road's surface over 4 m,
or over a quarter of a shorter piece; a track whose rails only touch the road's edge stands beside it; a piece within 15 m of
a level crossing of its line or of the end of a rail bridge is never on a road, nor one whose track stands more than 1 m
above or below the road there after the height solve: it runs beside the road on a bank or in a cut): the road runs along or over the
track where the line could not be moved away from it (the held ends of a line, a yard between roads, a sharp corner of the
data on a road). A run of at most 3 such pieces, or a run that reaches a dead end of the line (a siding's or a yard's end), is
not made, so the track has a short gap there; a longer run is kept and told, so that a main line is not cut. The message
names the railway stretch, the road, how many pieces and their metres, and whether they are left out or kept; no bed is shaped under them either, in either height solve (the bed would cut into the road). Where the pieces at the end of a line are left out, its buffer stop stands at the end of the last piece that is made. A buffer stop that would still stand on a road is pulled back along its track until it is off the road (up to
40 m, else it is left out), and the message says how far. Moving the road or the railway apart in the data, or tagging the
crossing, closes it. Only the build reports it, not the GUI or the MCP tools.

**`rail_in_water` (warning)**
A railway (its track, or the trackbed of an abandoned line) lies on ground that is in a lake or other water area of
OpenStreetMap, with no bridge over it, or its height here is more than 0.3 m away from the bed the water dug (the water
holds the ground of its bed). The line is looked at every 5 m and there is one finding for each run in the water,
at its first point, naming the stretch; a lake narrower than 5 m may slip between two looks. Give the line a bridge in the
data or move it. A track's height is also not changed where it merely runs beside water: a track that lies more than 0.25 m
below the bank top of a river or stream next to it is reported once for each stretch. A track never gives way to the water in either height solve: in the grid height solve its bed keeps the height it has without water (the bed here is every corner of the cells the track's bed crosses wherever the water holds one of them, so a river running beside a track does not pull it), and `rail_in_water` also stands where that bed lies under the water surface (the message gives its height and the surface's). The trackbed of an abandoned line that stands in water is interrupted there (no profile, no bed, no
path, 10 m more on both sides) and the finding says so; the track of an active line stays and only reports. Only the build
reports it, not the GUI or the MCP tools.

**`trackbed_gives_way` (information)**
An abandoned railway crosses the bed of a river without a bridge, or runs so near to a river that it
would have no bed beside it. The trackbed is interrupted there (no profile, no bed, no path, 10 m more on both sides) and the river has its bed. Nothing needs
fixing. Only the build reports it, not the GUI or the MCP tools.

**`rail_tunnel_omitted` (warning)**
A railway is a tunnel in OpenStreetMap. Náves builds no tunnels, so the line is left out there: no track, bed or path, and
the ground above is untouched. One finding for each run of tunnel stretches that meet end to end, at its first point,
naming them. Nothing needs fixing; the line starts again where the tunnel ends. Only the build reports it, not the GUI or the
MCP tools.

**`rail_grade` (warning)**
A railway is steeper than its limit (`max_grade` under `[rail]`, 4 % by default) where the height solve could not keep it,
for example where the track is held at both ends by something else. The message gives the grade found and the limit (also for a single piece that the solve left steeper than the limit by more than half a per cent, such as a bridge model that reaches past its line). Where
the ground alone is steeper than the limit the solve does not report this: it takes the limit and the terrain is cut or
filled to the track. Raise `max_grade` if the line may be steeper, or change the data. Only the build reports it, not the
GUI or the MCP tools.

**`rail_grade_change` (warning)**
The grade of a railway changes by more than 0.5 % from one piece to the next where the height solve could not keep it. The
message gives the change found and the limit. Only the build reports it, not the GUI or the MCP tools.

**`rail_earthwork_large` (warning)**
The ground under a railway has to be cut or filled by more than 10 m to carry the track at its profile. The profile keeps
its grade limits and the terrain follows it, so the cut or fill is made; the message names the stretch and the greatest
depth, and there is one message for each run of the stretch, not for each place. Consider another line, a tunnel or
a bridge in the data. The exception is the trackbed of an abandoned line (a gravel path on the old line, no track): where
it would need more than 10 m of cut or fill, it is interrupted there like at a bridge gap (no profile, no bed, no path, 10 m
more on both sides) and the message says so. Only the build reports it, not the GUI or the MCP tools.

**`road_rail_conflict` (warning)**
A road next to a railway cannot be driven (or misses the terrain, or wants another height than the track) where the
railway's bed or its cut or fill slopes hold the ground. The message "the road cannot come to the track's height" is
the height solve's: a road beside a railway may differ in height from the track by no more than the slope between their
edges takes (the rail's cut and fill slopes). The track's height is never changed for the road, so a road that cannot be
raised or lowered to the track's height within its own grade limits (or because a junction holds it) is reported there,
with the road's stretch id, the place on the track and how far over the two stand. No such tie is made where one of the two
is carried over or under the other: that is the line OpenStreetMap draws as the bridge or the tunnel — its deck — and, at
each of its end nodes, the one arm that carries on straightest through it, as far as the 25 m that lead up to it reach. The
bridge, not the tie's own stretch, is what has to cross the other line, because OpenStreetMap draws a bridge as a way of
its own between two ways that go on: there the clearance of the crossing sets the heights, and a deck is not pulled down to
the line it passes over. The line below is read the same way: a tie between the deck (or its continuation arm) and the
stretch the deck crosses falls, and so does one against the arm that carries that stretch on at an end node within 25 m of
the crossing, for as far as 25 m from the crossing reach, because a line that OpenStreetMap splits just below a bridge is
one line and its far side lies under the deck too. A bridge of one of the lines over a stream, a side arm at a bridge's end node, a hold that stops
short of the crossing and a level crossing keep their ties, because a road has to come to the track's height there anyway.
An active railway wins the ground over the road (it keeps its grade
limits), so the road gives way; the bed of an abandoned line (a trackbed) stays where it is drawn and asks the road for the room of a path (it asks nothing of a track or a waterway, and they ask nothing of it). The message names the road stretch and the rail stretch. The road's own finding is
reported as well. Move the road or the railway in the data, or give the road a bridge. The same finding is made where
a tight railway curve, widened outward, cuts across a road that runs beside the railway although no other candidate line
would avoid it (the widening takes a line that crosses each road as often as the OpenStreetMap line does, and the
OpenStreetMap lines of the two do not cross there), so no level crossing, block, barriers or tie are made and the road and the
railway overlap; the message says "runs beside". Where the road is one that OpenStreetMap draws as a
dead end at the track (the same rule as for the clearance: a road no other road goes on from, ending within its half width
and 5 m of the track's line) and the widened curve passes over that end, it is no `road_rail_conflict` but a
`corridor_exception`: the clearance counts such an end as a crossing at its foot; connect the road to the track with a
level crossing in the data, or end it short of the track. A road that goes on at a junction beside the track stays a
`road_rail_conflict`. A railway keeps 6 m between its centre line and the edge of a road that runs along
it (a ditch and a verge, not less than half the bed plus 1.5 m): the line is moved away from the road by up to 8 m before the track is laid (a
bigger move cannot be followed by the track), and the bed's cut or fill makes the room it stands on; where that is not enough the corridor step moves the road away from the line (by up to 20 m, and only as far as the room it removes asks). If the
track cannot follow the moved line it is laid on the line of OpenStreetMap again. The room is measured once, on the line of
OpenStreetMap: where the ground falls between the track and a road whose edge is within 15 m, the slope between them counts (never
more than 15 m in all; the height of the road counts at its centre line), a road further up a hillside only needs the 6 m;
the ground between the bed and such a road is one even slope from the edge of the bed to the road's edge, in both height
solves; a road that ends within 5 m of the line (a dead end, not a road that goes on at a junction there) is a crossing
there at the angle of its last 10 m, not a road beside it. Around a crossing the road counts as crossing only as far as a road at that angle needs to get
6 m away ((6 m + half the road's width) divided by the sine of the angle, so at most about 50 m, plus 4 m); a road that
crosses or ends at less than 11.5 degrees runs along the line and is a road beside it there, with no crossing; a road that crosses and then runs along the line is a road beside it from there on. A line is moved only where that lessens what is short in all (a track between two roads is not moved
from one towards the other), and the line the fit lays is kept only where it lacks less than the line of OpenStreetMap would
and where the moves do not break the track: a gap, a kink or a stretch left out that the track on the lines of OpenStreetMap
does not have, or a gap more than 5 cm wider or a kink more than 1 degree sharper than it has there, drops the move of that
stretch and of the stretches joined to it (where none of those is moved any more, of the stretches further along the line,
and in the end of the whole line). Where
the line cannot be moved far enough (an end of the line, a switch or a bridge holds it) the finding says how many metres of the
clearance are missing ("clearance"). A platform
that has no room beside its track (a road, the bed of another track, 2.4 m from its centre line) is not placed there, and the
finding ("platform at ...") says how short of the room it was and that the roads beside it could not be moved far enough for
it; the clearance runs of the tracks around such a platform are a `corridor_exception` with the cause `Platform`, held by
the stretch the platform lies beside. A track that shares a node with the platform's own track (its
continuation, a loop or a branch from a switch) has to stay as far from the platform as the own track: the continuation does, a
loop too close to the platform does not. Before the track is laid, another track that runs too close to where a platform
will stand is moved away from it as from a road (by the same rules, up to 8 m); the platform is left out only where that is
not enough. Only the build reports it, not the GUI or the MCP tools.

**`rail_clearance` (warning)**
A road bridge over a railway clears the track by less than 5.5 m, or a railway bridge over a road clears the road by less
than 4.5 m (measured from the surface of the line below to the underside of the deck), where the height solve could not
lift the deck or lower the line below any further. The message gives what was reached and the minimum. Give the bridge
more room in the data (a longer approach), or move the crossing. Only the build reports it, not the GUI or the MCP tools.

**`rail_level_crossing_step` (warning)**
A road and a railway cross level, but after the height solve their surfaces stand more than 10 cm apart at the crossing:
the rail's grade limit (or a junction that holds the road) did not let the road reach the track's height. The road has a
step there, and no crossing block is laid (in the grid height solve the road also gets no hump to a block's top and the ground
there is not raised for one). The message gives both heights. Move the crossing to flatter ground, or give
the road a bridge. The grid height solve reports the same rule where it could not hold the branch of a turnout at the height
of the turnout (the message says so and gives the difference). Only the build reports it, not the GUI or the MCP tools.

**`rail_bridge_not_built` (warning)**
An abandoned, disused or razed railway (it has a trackbed, not track) is a bridge in OpenStreetMap. Náves builds no
bridge for a trackbed: the trackbed, with its profile, its bed and its gravel path, ends at the gap on both sides. One
finding for each gap (a run of such stretches that meet end to end), naming the stretch ids. Nothing needs fixing; if the
bridge should stand, tag the line as an active railway. The same finding (with the reason "curve too tight for the bridge
models") is made for an active railway whose bridge curves so tightly that not even the short bridge models follow it:
no bridge is built and no track is laid over the gap; straighten the line in the OpenStreetMap data or in the project's
edits. A railway over a river that gets no bridge is reported under this rule too: its track
runs on over a causeway. Only the build reports it, not the GUI or the MCP tools.

## Water

What Náves reads and builds of rivers, streams and lakes is in [Water](water.md). `[water] build = false` in the project
file turns it off, and with it all findings of this section.

**Where roads and railways cross the water.** The build looks at the lines as they are after the corridor step and
decides each place where a road or a railway crosses a river, a stream or a creek, first from OpenStreetMap and then
from the size of the water:

| Crossing | What is made |
|---|---|
| OpenStreetMap bridge | the bed is dug under the deck, as before |
| bridge that the build makes as a fill, embankment or pipes | a culvert |
| `ford=*` (not `no`) on the road way, or a `ford` node on the road or the water | a ford: the bed under the road is raised to 0.5 m of water (a shallower class keeps its depth), with ramps of 1:3 along the water, and the road is tied to that bed and shapes the ground under itself |
| `tunnel=culvert` run of the water | a culvert, also where no road crosses it |
| river, none of the above | a bridge that Náves adds, with the bed dug under it; where none fits, a causeway |
| stream or creek, none of the above | a culvert |

**Bridges that Náves adds.** A road or an active railway that crosses a river without a bridge in OpenStreetMap gets
one. A road is cut from bank to bank, as far as the river's bed and banks take the ground along it and at least as far
as the channel is wide at the top of its banks (longer for a flat crossing); beyond that width only while the road still
leads away from the water (45 degrees or more), so a bridge does not follow a road that runs beside the river. The cut
goes on into the road that continues it, whatever the turn at that point, and is made one with a bridge over a dip or a
railway that meets it or is less than 6 m away. That cut then gets its part as an OpenStreetMap bridge does (panels, a
model or a curve, growing into the road beside it). An added road bridge does not take a model whose underside would
hang into the ground under it, as the river's bed and banks leave it, with the deck 0.5 m over the water, or whose parts
would run past the cut and off the ground it goes through, their end more than 3 m in the air; a flatter model or panels
stand there. On flat land that is usually panels. A railway's bridge is as long as the channel, in whole models of the
longest rail bridge. Where no bridge can be built (a junction, the end of the road, another bridge or a tunnel stands in
the ground the river takes, the fit leaves nothing open underneath, the game has no rail bridge model, the models cannot
follow the track, or what was built does not reach from one side of the bed to the other) the line crosses on a
**causeway**: it keeps its own ground, and bed and water stop beside it as at a culvert. A road's causeway is reported as
`road_over_water`, a railway's as `rail_bridge_not_built`, each with the reason. No dip bridge is built over such a
crossing; a bridge over a railway stays.

A panel bridge that Náves adds may reach a few metres further than the cut, so that no gap stays where less road than
the shortest straight piece would be left beside it or the pieces stop short of it; it may then end on a junction. A
crumb of a cut beyond a node, out of the bed and shorter than a straight piece, is not made. A road that crosses a
railway beside the river is read level or not on the whole line, as without the river.

Both height solves raise a road's bridge until the underside of its deck is 0.5 m over the water, for a bridge that
Náves adds as for one from OpenStreetMap, so that it is not lifted at the cost of the roads beside it; a railway's height
is never changed for water. Every deck under 2 m is reported as `water_clearance`, and so is a bridge over water whose
model's thickness is not known. The thickness is one figure for the whole bridge, so under an arch the room near its
ends is less than the finding says. An arch bridge needs much room under its deck: where the road then has to stand high
above the banks, its ends may not be met by the ground (see `bridge_buried` and `road_misses_terrain`).

At a culvert the bed and the water pieces stop half the road's width plus 2 m from its line (half the rail bed's for a
railway), at most 40 m along the water from the crossing, and the ground there is left as it was; a row of concrete
pipes leads the water through ([Crossings](water.md#crossings)). Further along the water than two cells from that stretch only the
ground under the road itself is kept from the bed, and a road or a path that leaves the road at a node to run beside the
water takes nothing of it. Where several roads or railways cross close together, the stretches of one water join where less than 6 m of bed would be open between them, but
never to more than 80 m from where the first one starts; what lies beyond stays water, except under the road
or railway itself at each of its crossings, so that none is dug through. No bed of another reach is dug into the channel the culvert covers. A railway never fords, an abandoned line gets no bridge, a tunnel
and a place inside a lake cross nothing. The progress output counts the crossings of each kind. In the grid height
solve the ground at a ford comes down to the bed over a few metres only, so look at `road_misses_terrain` there.

**`water_clearance` (warning)**
The deck of a bridge stands less than 2 m over the water under it, measured from the water surface to the underside of
the deck. The message names the bridge and the height (negative where the deck is in the water). A road bridge is only
lifted until it has 0.5 m, so one that stands low is reported; it is also the finding for a bridge over water whose
model's thickness is not known; a road gets this as well where its grade limits, a
junction or a bridge end held to its ground do not let it rise. A track keeps its height for the water, so a railway bridge
on low ground is reported as it is. Move the junction or the line in the OpenStreetMap data, or accept it.

**`waterway_reversed` (warning)**
A waterway whose direction in OpenStreetMap contradicts the terrain over its whole length: the ground at its end stands
higher than at its start, so the water would have to run uphill. The line is read the other way round (the water flows
from the high end), and the finding names the way and the metres it rises. It is an error of the OpenStreetMap data; the
build corrects it, so nothing has to be done unless the terrain is the thing that is wrong.

**`waterway_tunnel_omitted` (warning)**
A waterway tagged `tunnel=*` other than `culvert`: it runs through a tunnel, so no water of it is at the surface and no
bed of it is dug. The finding names the way; the reaches it would have become are left out. A `tunnel=culvert` is not
this: a culvert runs on under a road at its level, and its reach is kept (the crossing is the road's).

**`waterway_loop_cut` (warning)**
A loop of the water: waterways that lead back into each other, so that the water of the loop has no mouth to run out of
and no direction the levels could follow. The loop is cut at the reach whose end stands highest above its start — the
one that fights the terrain most, and where two of them rise alike the one whose id comes first — and the finding names
that reach. It is an error of the OpenStreetMap data (a way drawn the wrong way round to a junction, a ditch mapped as a
ring); the build corrects it, so nothing has to be done unless the water of the loop should run to a lake or a river the
map does not draw. A braid that splits and rejoins is no loop and is not cut.

**`waterway_uphill` (warning)**
The water of a waterway is out of step with the ground under it, or with the water it flows into. Three cases give the
finding, and it names the reach first:

- **Backwater.** A reach flows into a lake over ground that lies below the lake's surface: the lake's water backs it up,
  and the bank of the reach stands as high above the terrain as the dip is deep. The finding names the metres it stands
  above its ground and where, once that is more than half a metre; a shallower dip is not reported.
- **The water of the lake it flows out of.** The first metre of a reach that leaves a lake is the lake's own water, and
  it may stand above the ground there: the reach starts at the lake's level, whether the terrain under its first knot
  reaches that level or not. The finding says so in those words, and names the metres. This and the backwater above are
  the two cases where the water of a reach stands above its own ground.
- **Ending under its lake.** A reach arrives at its lake more than half a metre under its surface and never meets it: the
  lake's water stands over the reach's mouth. The finding names the metres it is short. Before that is said, the lake is
  lowered by up to two metres to meet the lowest water that arrives at it, because the elevation data is a surface model
  and a wooded or built-up shore stands above the water. A lake the pass had to release out of a loop of the water — a
  mill race of two reaches, or two lakes that feed each other — is still lowered to the water that arrives at it from the
  reaches the pass has already solved, and takes the **lower** of that water and its own shore (the height a tenth of
  its outline lies under); it is a lake on that loop that is released, never one that merely lies below it.
  What the released lake still cannot meet is reported, not met.

It also names a reach the terrain model has no height along at all, whose water is carried flat at the level it starts at:
there is no ground to follow, so the level is a guess. A reach that is a cutting — water below its ground — is not this:
that is earthwork, not water.

**`lake_too_shallow` (warning)**
A lake has no place deep enough for a player to swim. Its bed is dug inside its outline to the level less
`[water] lake_depth_m` (3 m by default) and its shore runs down to it — 1:5 for the first 5 m from the outline, which drop
1 m, and then 1:2 — so a lake with no place 9 m inside its outline (at the default depth) never reaches the bed: the
finding names the lake, the depth its water reaches at its deepest and the depth of the bed it asks for. Nothing is wrong with the map — a pond is a pond — but a lake that
should be swimmable is drawn too small in OpenStreetMap, or the project's depth is deeper than the lake can take. Lower
`lake_depth_m` (no lower than 1.5 m, the depth a player swims in) or accept the shallow water.

**`lake_left_out` (warning)**
A lake gets neither water nor bed: its place keeps the lie of the land, is painted as the bed of a pond and has no plants. Nothing
is wrong with the map. The message gives one of
three reasons:

- "it is so small that the terrain's grid would make a square hole of it": the terrain has a height every few metres only
  (4 m on the example), too few for a shore that follows the outline. Draw the pond larger in OpenStreetMap to get it.
- "the ground around it is too low for its water to end in it": it lies on a slope, or beside a valley or a road, and the
  edge of its water would hang in the air over most of it, also after the lake came down by 1 m. Level the ground around
  it with a height edit.
- "what is built and dug beside it leaves its edge ... m in the air": its shore was closed, but the bed of a stream or a
  road built beside it opened it by more than half a metre (ponds of less than 1000 m² on the map only). It has its bed, but no water,
  and a stream that meets it ends in the ground before it.

**`water_above_road` (warning)**
A river, stream or lake lies right beside a road (within one terrain cell of its edge or past its end) and more than 0.5 m above it,
with no ground between them that reaches the water: from the road one looks at the edge of the water. The finding names
the road, the water, how high it stands and over how many metres. "... would stand beside the road ... and is left out
there" means that this stretch of the river or stream has no water; the water has come down as far as it may before
([water](water.md#beside-roads-tracks-and-lots)). "... stands beside the road ..." means that it is still there, as a lake
or a remainder of a piece. Move the waterway or the road apart in OpenStreetMap, so that a bank fits between them, or
accept the gap.

**`bridge_end_hole` (warning)**
The road at the end of a bridge has neither the deck nor ground under it: at least 0.5 m² of the carriageway within 8 m
of the deck lie more than 0.3 m above the ground. The build raises the ground there to the road, except where that would
bury another road, so this is left mostly where a second road passes close to the end of the deck. The finding names the
bridge, how much of the road is open and how deep. Look at the place in the game, and shape the ground by hand where a
wheel would fall in. It also comes where you deleted, replaced or moved away a slab that carried the road before a
short deck ([water](water.md#crossings)): reset that edit.

**`river_closed` (warning)**
A river, or the upper course of one under a bridge, has no water to see over more than 2 m of its line. Mostly the ground of roads and tracks closes it, under a bridge that is
short for the river or between roads that run close beside each other, and there was no way to dig it open without a hole in a road
([water](water.md#crossings)). The finding names the river or stream, how many metres, and whether a pipe lies there (it may be on one side
only) or the river just stops and goes on behind. A larger `terrain_size` has fewer such places. In OpenStreetMap a longer bridge or a river drawn further
from the road helps.

**`water_crossing_closed` (warning)**
A road or a railway crosses a stream or a creek in a culvert and lies too low over its bed for a pipe of 1 m with half a metre of
ground over it. The finding names both, how much height is missing and what is in the way: the lake or the larger water the stream
flows into, which keeps its level, or the limit of 4 m the water comes down by, where a railway keeps its height or a road cannot rise
within its grade. Where a pipe still found its way under it, a little lower than the bed, nothing is told. The road was asked to rise for
it in both height solves. A railway's height or a road drawn a little further up the
water helps.

A finding that says the road "closes" the water was made when the pipes were laid on the finished ground. There the height is enough at the
road, but not for a whole row from bed to bed; or the bed falls so much right at the road that a pipe which fits under it would end
in the ground on its upper side; or the water has no bed there that a pipe could lie on. Every crossing is told once.

**`river_wider_than_pieces` (warning)**
A river is wider than the rows of the game's water pieces can cover. Each piece is as wide as the trough of its own
stretch needs (the ground's width at the water level plus 0.3 m a side); a side that does not close within the top of
the channel and one more terrain cell is open and counts as the channel's own width. A river is laid with rows of
`river_24` pieces side by side, 4 at most, each overlapping the next by at least 2 m, and the finding is made only for a
river (not a stream) and only where a run of 20 m or more needs more than those rows cover. It names the reach, the
width the water needs on one side of its centre line and how much of it is left without a piece. Narrow the waterway in
OpenStreetMap (a `width` tag on the way, or a smaller area of a river), or accept water that does not reach the far
bank.

**`water_leak` (warning)**
Water where it should not be seen. Four cases give the finding:

- **A reach.** The visible edge of the pieces, as they are laid, stands more than 1.0 m over dry ground, along 10 m of
  the reach's length or more: the ground beside the water lies far under the water surface, so the edge of the water
  sheet hangs in the air. The edge under a neighbouring piece that stands as high, and the ends of a piece, do not count;
  a bank cut away by less than that makes no finding. The finding names the reach, how far the water stands over the
  ground at the worst place (which is the place of the finding) and how long the run is. Often it is a reach on a cross
  slope or beside a lake that backs it up; the level solve's finding `waterway_uphill` then says why.
- **An end at a culvert.** The water sheet stops where a road or a railway takes it under, or where all the other water
  at a node runs in a culvert (a `tunnel=culvert` way of its own), or where it is left out beside a road (`water_above_road`). Where the edge of the sheet there stands more than
  0.3 m over the ground, which is where the road or its earthwork lies lower than the water, and no other piece of
  water lies over that place, the finding says "ends in the air at a culvert or where it is left out" with the worst place and how many ends of the reach
  are open.
- **A lake.** Ground outside the lake's outline lies under its water: an island drawn there, or the channel of a waterway
  that flows in or out, which keeps its own ground. One finding per lake names it, how many square metres lie under the
  water (more than 0.3 m, 16 m2 or more) and how deep the worst place is, which is the place of the finding. Draw the
  lake's outline more closely in OpenStreetMap, or accept the water at its shore.
- **The edge of a lake.** An edge or a corner of its planes (`lake_50x50`) stands more than 5 cm over the finished ground,
  and no other water hides it. The planes are chosen so that none does; this is left where a road, a track or a waterway
  took the ground away afterwards. One finding per lake that has none of the kind above, with the length and the worst
  place.

**`water_step` (warning)**
Two water pieces of a river or stream that follow each other, or the last piece and the lake it runs into, meet with a
step of more than 0.3 m, which shows as the edge of a sheet. One finding per reach names the highest step, which is the
place of the finding, and how many there are. It mostly happens at a sharp bend on a slope, or where a lake stands lower
than the end of its stream. Draw the bend or the mouth more closely in OpenStreetMap, or put rocks there in the editor.

**`water_corner` (warning)**
A corner of a water piece of a river, stream or creek stands more than 5 cm over the ground, and no other water covers it (water less
than 0.1 m lower counts as cover), so that the water shows as a sheet. One finding per reach gives the number of its corners that show and
the worst height, which is the place of the finding. It mostly happens at sharp bends, beside a road that lies lower than
the water and where the ground beside a river falls away. Put rocks or bushes there in the editor, or draw the waterway where the
ground is lower.

## Vegetation

These are the findings and errors of the [vegetation](vegetation.md).

**`.../addons/plants.pbo not found; the vegetation is read from the plant archives of the DayZ Server install ...`
(the build stops)**
The DayZ Server install is missing, incomplete or not where Náves looks. Set `DAYZ_SERVER`, or the path in
**Settings**, **External tools**, or verify the game files in Steam. The editor and the MCP server make the map without
the vegetation, forest objects and rocks and warn about it (*the vegetation, the forest objects and the rocks are left
out: ...*, in the log and under **Problems**). Your edits of trees, forest objects and
rocks wait meanwhile (*... edit(s) of trees wait until the vegetation is built*); nothing is lost. With
`[vegetation] density = 0` the file is needed only when you moved a tree or replaced it with one of the game's. Náves' own
plants are left out with the others.

**`<file>: cannot read the file: ...`, `<file>: cannot decode GeoTIFF: ...` or `<file>: unsupported tree cover file: ...`
(the build stops)**
A file listed in `sources.tree_cover` is missing, damaged or not a [tree cover file](project-file.md#sourcestree_cover).
The message names the file. If `naves treecover fetch` made it, fetch it again with `--refresh` (see
[`naves treecover fetch`](cli.md#naves-treecover-fetch)). A file of your own is not fetched: restore it. Or take the entry
out of `naves.toml`. The editor and the MCP server make the map without the vegetation, forest objects and rocks and warn
about it (*... are left out: `<file>`: cannot read the file ...*); press **Ctrl+R** once the file is there. When
[all the densities are 0](vegetation.md#turning-them-off), a build goes on without the tree cover files and warns
(*the tree cover files are not used: ...*).
For `parts of the image are missing (a sparse file)`, first make sure that the file has a NoData value above 100
(`gdal_edit.py -a_nodata 255 in.tif` sets one; without it the gaps are filled with 0, no trees), then rewrite it with
`gdal_translate -co SPARSE_OK=FALSE in.tif out.tif`.

**`the map's centre lies outside Europe, and the default altitude bands are Europe's ...` (warning)**
The default [altitude bands](vegetation.md) hold the species and heights of Europe. The map uses them anyway; write
your own `[[vegetation.band]]` in `naves.toml` for what grows there. Where Europe ends is a rough outline: near the
Mediterranean, the Caucasus or the Urals the warning can be there, or missing, for a place just across it.

**`the whole map lies above the tree line (... m), so little or no forest grows ...` (warning)**
No ground of the map is below the top of the last band with trees (the height in the message), and no tree cover file is
listed. The tree line of a place moves up and down with the slope's aspect and some noise, so shady slopes just above it
can still carry trees. Run
[`naves treecover fetch`](cli.md#naves-treecover-fetch): where the measured trees go higher than the bands, the tree
line moves to them. Or set higher `[[vegetation.band]]`; with bands of your own the warning asks for that only.

**`the map rises above the tree line (... m) and lists no tree cover file ...` (warning)**
The map has ground above and below the tree line (the height in the message), and how dense the forest stands there is
made up by a seeded noise. Run [`naves treecover fetch`](cli.md#naves-treecover-fetch) for the measured density and the
measured tree line. The map builds without it too.

**The forests look random, not like the real ones**
No tree cover file is listed in `sources.tree_cover` (the build says that the forest density is random), or none
measures the place (`density_measured_share` in `report.json` is low). Run [`naves treecover fetch`](cli.md#naves-treecover-fetch).
A `[[fill]]` `forest` of your own does not use the data. A project in Europe that lists only the Hansen file (fetched
with `--source hansen`) gets the finer Copernicus data with `naves treecover fetch`.

**`the EU source failed: ...` (warning, `naves treecover fetch`, `naves fetch`)**
The Copernicus service did not answer, so the run went on with the Hansen data, which covers the whole world at 30 m
instead of 10 m, and `sources.tree_cover` lists the Hansen file. A Copernicus file from an earlier run stays listed.
Once the service answers again, `naves treecover fetch --source eu` fetches the finer data.

**`the EU source failed: ...` or `the Hansen source failed: ...` (`naves treecover fetch`, `naves fetch`)**
The source you asked for with [`--source`](cli.md#naves-treecover-fetch) cannot be reached or answered something
unusable, or both sources of a default run failed; the message names each and its reason. Try again later, or take
only the other one with `--source`, which the message names.

**`tree_on_road`, `tree_in_water`, `tree_on_rail`, `tree_in_building` (warning)**
A tree, bush or hedge plant stands inside the outline of a road or path, a water bank, a rail bed, or a building, lot,
bridge deck, placed model, ski piste or aeroway (the last two are reported as `tree_in_building`). The plants are kept clear of all of these, so this means the exclusion went wrong at that
place (an edit of yours that moved a tree there is not an error of the build, but is reported too). Move or delete the
tree, and report the place if no edit of yours is near. Only the build reports it, not the GUI or the MCP tools.

**`tree_above_tree_line` (warning)**
A tree (not a bush) stands at an effective height (real height plus the tree-line noise and aspect, see the Vegetation
chapter) where the altitude bands let no tree grow (above the last band with trees; the lowest 100 m of a belt of bushes
above it allow single trees on the alpine profile, and only the small Scots pines of the belt (the `dwarf_pine` fill and scrub) may stand in the belt). Usually a tree edit that moved a tree up the slope, or `[[vegetation.band]]` entries that end below
the terrain. Only the build reports it, not the GUI or the MCP tools.

**`vegetation_followers_dropped` (information)**
Hedges, tree rows or single trees beside a road, rail or waterway that the build moved lost a part or all of themselves
for want of a free place. One finding per build with the count; its place is where the line with the longest dropped part begins. See
[Vegetation](vegetation.md#hedges-and-roadside-trees-move-with-the-road). Only the build reports it, not the GUI or the
MCP tools.

**`vegetation_model_missing` (warning)**
A model in the vegetation tag file (`vegetation-tags.toml` beside `naves.toml`, or the shipped one) or in the `models`
of a `[[fill]]` is not in the game's plant archives of your install (nor a plant of Náves), or its size cannot be read. The entry is left out
(a `[[fill]]` without a model left picks from the tag file). For an archive that is
not installed at all (the Sakhal, Bliss or Nasdara DLC) there is one finding for the whole archive, with the number of
models; ignore it if the map does not use that climate. Only the build reports it, not the GUI or the MCP tools.

**`vegetation_model_untagged` (information)**
The game has a tree, bush or dead-wood model (`t_`, `b_` or `d_` in its file name) that the tag file does not list,
for example a model of a game update. It is never used. A few models are left out on purpose and not reported
(low `w` models, models without a species, test and cut-tree models). Add a line for it to `vegetation-tags.toml` (see
[the project file](project-file.md)). Only the build reports it, not the GUI or the MCP tools.

## Power lines

The power line stage is not switched on yet; these findings are those it will give. Only the build reports them, not
the GUI or the MCP tools.

**`power_line_interrupted` (warning)**
A power line is not built through at this place: a pole or tower found no free place, a line is too short to end
beside the place where lines meet, a deleted pole left its neighbours more than 126 m apart, a joint pole or tower
where lines meet was deleted, or a pole or tower was replaced by a model that has no known attachment points for the
wires of its line. Restore it, move what is in its way, lengthen the line, or use one of the game's wooden power poles
(`Power_Pole_Wood5`, its `_End` and `_J` variants, or `Power_Pole_Wood4_A`) for a small line and `Power_HV_Tower` for
a high-voltage line.

Where more than 32 ends of high-voltage lines meet at one place, one finding there says that the other lines are not
built, and names their ways (the first 20, then how many more).

**`power_span_without_wires` (warning)**
Two poles or towers stand without wires between them: the wires would hang too low over a road, rail or the ground, or cross
another line too closely, and nothing the build tried helped; or your edit left the poles too close together, or
replaced a joint pole, where lines meet, by a plain one, on which the third line cannot hang. A missing wire is better
than one that stops a truck. Move one of the two to higher ground, or restore the one you replaced.

**`power_wire_through_tower` (warning)**
The wires of one power line run through a high-voltage tower they do not end at: two lines run too close or cross right
at a tower, or a line leaves a meeting point at so small an angle that its tower cannot stand clear. There is one
finding for each tower; it names the lines. The wires and the tower are built all the same: move the tower, or edit the
line so that it keeps away. Wooden poles are not checked.

**`power_wire_low` (warning)**
After an edit of yours a wire hangs lower than it should (6 m over a road, lot or bridge deck, 7 m over a rail, 5 m
over the ground, 1 m over another line) or, on a small line, is longer than the 126 m of the official maps. It is built all the same:
look at it and decide. The finding also tells of wires that pass over a model you placed, or one you put in the place
of a generated one, with their height above the ground; check that they clear it. Nothing is changed there.

## Forest objects and rocks

The error comes from the build only. The finding also comes when the roads are generated, so the editor lists it too.

**`the model ... of a forest object or a rock cannot be read from the DayZ install: ...`** or
**`the installed model ... is ..., Náves knows it with ...; its box has to be measured again`**
The build stands the forest objects and rocks on the ground by the measured boxes of the game's models. A model that
the DayZ install lacks, cannot be read, or has a box more than 5 cm off (a game update, or a mod that overrides it)
stops the build. Verify the game files in Steam, take the overriding mod out of the project, or report it to Náves.

**`forest_object_left_out` (warning)**
A hunting stand or feeding place of OpenStreetMap (`amenity=hunting_stand`, `amenity=game_feeding`) has no free
place within 25 m of where it is mapped: a road, water, a building, a lot or the like is in the way, or, for a stand,
the wires of a power line or an aerialway. It is left out. The finding names the OpenStreetMap element.

## Buildings

The buildings come with the generation itself: `naves build` and the editor's **Ctrl+R** run the same one, so a
generation places the buildings of OpenStreetMap when they are switched on, and what it found of them stands in its
list of problems. They are switched off in this release, so no generation has any and the editor shows nothing of
them. A building is told by its OpenStreetMap id, as `way/7` or `relation/7`; the rows of **Buildings not placed** on
the Objects level carry it and offer to ask for a building that was left out
([the GUI](gui.md#buildings-the-build-did-not-place)). What the build does with them is on
[the page about buildings](buildings.md).

**`landmark_dropped` (warning)**
A landmark, or a building you asked for under `[[wanted]]`, is not built: there was no room for it among the roads,
the water and the other buildings, nowhere within its reach was ground that takes it, or no model of what it is in
the install. The finding names the building, what it is in the words of a person (`a railway station`, `an office
building`) and why; one you asked for is told as `The building way/7 (a house) that you want back`, one that is a
landmark by itself as `The landmark ...`. A **railway station** says `stations are not built yet, their ground is kept
free for the railway`: the game has stations, so nothing of the install is missing.

**`building_no_free_entrance` (warning)**
No door of a building has free ground in front of it. The finding names what stands there: `water`, `a rail bed`, `a
bridge deck`, `the building way/8`, `another part of it` or `a model the user placed`. A road is no obstacle, houses
stand along roads on purpose, and neither is the ground of an island in a lake. It is built all the same; move what
stands in front of a door.

**`building_pad_at_limit` (warning)**
The ground under a building and 1.5 m around it was moved to within 10 cm of what a house may be moved (2.4 m of
2.5 m, and 3.9 m of 4 m for a landmark or a building you placed): the site is steep or a neighbour is close. There
are **at most two such findings per map**, one for the buildings and one for the landmarks and the buildings you
placed: each stands at the building whose ground was moved the most, says how many buildings there are and names the
first five, the ones moved the most first, with their metres. The finding is no fault of the build, it is the shape of
the terrain; a steeper site is refused altogether and told as `landmark_dropped`. How many pads were moved to within
0.5 m of their limit is `earth.near_limit` in `build/report.json`.

**`building_category_without_model` (warning)**
Buildings of a category are dropped because the install has no model of it, nor of a category near it (a school falls
back to the models of an office building). A palace is built of the models of its parts and says so. The finding names
the category, how many of it were dropped and the first of their ids; one finding per category. A **railway station**
and a **ruin that was no castle** get no such finding: they are dropped on purpose, and the report counts them as
`no_model` instead.

**`building_model_missing` (warning)**
An edit names a model that is in no archive of the game or of the project's mods, for a building that OpenStreetMap
has. The building is chosen anew, as if the edit were not there; correct the model of the edit or take the mod it
comes from into the project.

**`building_step` (warning)**
A building you placed stands with a step of more than 0.4 m at a door or with a gap of more than 5 cm under its
foundation: it stands where you put it, on ground that was shaped as far as a landmark's earth goes, and nothing of it
is moved. Move it to flatter ground or remove the edit.

**`building_check` (warning)**
A building stands wrong where you did not put it: two outlines overlap, or it stands nearer to a road, a rail bed,
water or a lot than that keeps free, or the ground stands above its floor or its foundation hangs in the air. That is
a bug of Náves; report it with the project. A building you placed yourself is told with other words, as nothing of it
is changed.

**`... is not there: no building has loot`**
The mission's `mapgroupproto.xml` is not in the DayZ Server install, so no building gets an entry in
`mapgrouppos.xml` and no building has loot. The buildings are built all the same, and the warning comes once. Install
*DayZ Server* from Steam, or set `DAYZ_SERVER` (or the path under Settings, External tools).

**`the archive ... of the buildings is not in ..., which the models of the world are read from`**
The catalogue of the building models remembers the models of an archive that the game install no longer has: a game
file that was removed, or an install that is not complete. The models of that archive are not used, the buildings that
would have taken one are built of another model of their category, and the warning names the archive once. Verify the
game files of DayZ in Steam.

## Roads

**`.../structures_roads.pbo not found; the road pieces are read from the DayZ Server install`**
The roads are built from the game's own pieces, which `naves build` reads from the DayZ Server install
(`addons/structures_roads.pbo`). Install *DayZ Server* from Steam, or set `DAYZ_SERVER` or the path under Settings,
External tools.

**`binarize could not open N road model(s) (...)`**
`binarize` looks for the road models below its `P:` drive, where `naves build` unpacks them from
`addons/structures_roads.pbo` (and, when the map uses them, the Sakhal bridges, the concrete pipe and the power
poles and towers from their archives: the wooden poles are in `addons/structures_industrial_bliss.pbo`, the tower in
`addons/structures_industrial.pbo`) and removes them again after
the run. If it still cannot open one, the game's files are
not what Náves expects (a game update, a damaged PBO); the message names the models and the binarize log
(`build/logs/binarize.log`). The one `Cannot open object` line with an empty name that every build logs is harmless.

**`the model ... is in no archive of the game or of the chosen mods`**
A placed or replacing model is not in any `.pbo` of the DayZ game install. The mod it comes from may be missing, or
the path in `edits/objects.toml` is wrong. Set `DAYZ` (or the path under Settings, External tools) to the game
install, or delete the entry.

**`the world plants needs the archive naves_plants.pbo for the plants of Náves, but ...`**
The archive of a world is named `naves_<world>.pbo`, and the archive of Náves' own plant models is `naves_plants.pbo`,
so a world with the name `plants` cannot use them. Change `world` in `naves.toml`, or take the plants out: they
stand in the alpine dwarf-pine belt, where a `[[fill]]` names them, and where you placed one (paths with
`naves\plants\`).

**`binarize found no road directions in a world with roads`**
Every `Road N dirs` line of the binarize log is 0, so the world file has no road network. Look at the log for why.

**`cannot read ...pbo`, `cannot unpack ...pbo`**
Náves could not read the PBO (damaged, truncated, not a PBO); the message names the file and what is wrong with it. The result of a successful read is cached in
`$XDG_CACHE_HOME/naves/catalog` (else `~/.cache/naves/catalog`); delete the folder to read the game again.

**A build is fast the second time and slow the first, or a build got slow again**
The fits of road and rail pieces are kept between builds in `$XDG_CACHE_HOME/naves/fit` (else
`~/.cache/naves/fit`, else the temporary folder), so the second build of a project makes none of
them. Deleting that folder is always safe: it only makes the next build slow again. A build that
should be fast and is not usually changed its input (a moved or re-tagged line, an edited piece, a
new Náves or a newer game): those fits are misses by design, because a fit of other input could put
a wrong piece of road into the map. `naves build --no-cache` and `NAVES_CACHE=off` make every fit
again; both give the same map. The folder is kept at 2 GiB (least recently used fits go first) and a
damaged file in it is a miss, never an error.

**`the model ... cannot be read`**
A model of the game is not in the layout Náves expects (ODOL version 56, as of DayZ 1.30). The game was probably
updated; the message names the model.

**`not_drivable`, `road_misses_terrain`, `road_grade` ... in the warnings**
Every line names the rule and a position in map metres. The same findings, with the numbers of the network, are in
`build/report.json`. A road is **not drivable** when it is steeper than a vehicle manages on its surface (30 % on
asphalt and streets; 40 % on gravel tracks, a car at the top of its range; 50 % on dirt tracks, a 4WD; estimates, not
driven in the game)
or more than 20 % tilted across. Between the family's aim and that limit it is amber: steep or tilted, but still
drivable. A road is steeper than its family's aim where the ground is steeper (it follows the ground within the limit
of its family, nine tenths of what vehicles manage); that is why a road on a steep hillside can be amber for a long
stretch. A road can be too steep because the real road is
steep and the map is small (a horizontal scale below 1 steepens everything): raise `[scale] horizontal`, or accept the
finding. `road_misses_terrain` and a road
that is not drivable because it leans sideways usually mean two roads closer than about 25 m at different heights
(a hairpin on a steep flank, parallel streets): the terrain grid cannot follow both. A larger `[scale] horizontal`
moves roads further apart in map metres; otherwise accept the finding. `road_grade` says either "Grade 31 % exceeds
the limit of 27 %" (a stretch that is steeper than the hard limit of its family, the ceiling, not its aim; usually where
a bridge deck, a junction that cannot give way or two roads at very different heights ask for more than the road can
climb) or "Crest or dip too
sharp: vertical radius 40 m, the minimum is 60 m" (the grade changes faster than a vehicle's suspension and view
allow over a crest or a dip) or "The grade changes by 14 % at one point, the most a vehicle takes there is 10 %" (next
to a junction or the end of a bridge deck, within 25 m of it along the road, the grade may change by 10 % at one joint
because a short ramp there is fine; the finding says that a ramp needed more, usually because the junction's plane or
the deck's level was kept and the height difference is large for the length between them. Both values are estimates,
not yet driven in the game, and so is the idea that a break of 14 % is a bump taken at low speed rather than a step). On steep ground with hairpins a finer grid
follows the roads more closely, but it does not remove the findings: on the Berchtesgaden example `road_misses_terrain`
is 4604 at `terrain_size = 1024` and 4015 at 2048, `road_conflict` 749 and 1130. The finer grid costs build time and PBO
size: with the roads the build takes 350 s, 1.8 GiB and gives a 223 MB PBO at 2048, against 325 s, 1.7 GiB and 78 MB at
1024 (without roads: 38 s and 220 MB against 16 s and 75 MB). These figures were measured on a 6.4 km map at 2048,
a grid the game client cannot show (cells of 3.1 m); a finer grid than 1024 needs a map of at least 8 192 m, see
[the grid](project-file.md#grid).

**`the road heights are not solved: <n> unknowns, <m> rows: <status>` or `the road heights cannot be solved: no ground data under the road at (x, y)`**
The build stops. The heights of all roads, with the clearance under bridges over roads, are one calculation; the
first message means the solver found no solution (the message names the size of the problem and the solver's
status), the second that the input is malformed, for example a road with no ground data under it.
There is no setting that changes this. A project with roads should always have a solution, so this is a fault of the
program: report it with the project (`naves.toml`, the edits and the OSM extract) and the message.

**`junction_too_steep`: "Junctions too close for their heights: 12.0 m over 50 m"**
Two junctions have ground heights that differ by more than the road between them may climb, and moving them toward
each other (which the build does, as far as it takes) was not enough, for instance because a roundabout's plane holds
one of them, or a bridge deck that has to clear a road holds the other. The
position is the middle between the two. Move one of the roads (a different OSM node for the side road), or accept
the finding: the road between them is then steeper than its limit and shows as `road_grade`.

**`bank_too_steep`: "The grid height solve could not keep the bank here: the bank is 0.42 m steeper than the cut or fill slope allows"**
Two neighbouring terrain vertices beside a road differ by more than a cutting or an embankment may rise or fall there:
45° for a cutting (rise over run 1.0) and 34° for an embankment (0.667), each over the terrain cell between the two
vertices. The bank lies outside the roads' own footprints, and the position is the middle between the two vertices.
Where the original ground already jumps by more than that over a cell (a cliff, a step) the jump it found is what
counts, so the solve leaves such ground as it is and never reports it.
Only the experimental grid height solve reports this: it moves the terrain vertices around the roads, and the bank is
the rule that gives way where two roads at different heights are closer together than the ground can fall between them
(a hairpin on a steep flank, parallel streets), or where an edit holds a vertex. Usually accept it: the ground beside
the road is steeper than a cut would be, which a player sees as a wall. To get rid of it, move the roads further apart
(`[scale] horizontal`, a different OSM node), which gives the bank the cells it needs.

**`road_far_from_ground`: "Cut 40.0 m deep; 30 m fit this ground" or "Embankment 45.0 m high; 30 m fit this ground"**
A piece of road is planned further from the original ground than fits its terrain. The limit is 30 m on gentle
ground and grows with the side slope of the ground across the road (0.20 and below: 30 m; 0.40: 65 m; 0.60 and
above: 100 m), since a road on a steep mountainside is cut into it or built out from it. The position is the middle
of the piece, which is measured at its middle against the ground before any road shaped it; bridges are not
measured. It usually means a road held to a height far from its ground, for instance by a junction on a
different slope, or a wrong node of the OSM data. Move the junction or fix the data, or accept the finding.

**`road_over_water`: "Road crosses water 6 m below it without a bridge; look at it"**
It also reads "no bridge over the river ... for road ...: it goes over on a causeway and the
water stops beside it", with the reason no bridge is built (see *Water* above).
The road stands more than 3 m above the original ground over a run where a stream, a river, a canal or a lake lies
under it, and it gets no bridge: the dip is less than 8 m deep (a bridge is built from 8 m), the run is shorter than
half a bridge model, a model would reach a junction or the end of the road, or the road bends more than 2 m off the
straight line of a model. The road is left as it was solved, and the
ground under it as the build leaves it (a fill, as for any road); the position is the middle of the run and the number
is how far the road stands above the ground. Look at it in the game or the map: replace the pieces by a bridge in
`edits/objects.toml`, move the OSM line, or accept it. Dips without water are filled and not reported.

**`bridge_clearance`: "A bridge clears the road below by only 1.6 m, the minimum is 4.5 m"**
A bridge crosses another road without a shared node and there are not 4.5 m between that road and the deck
(measured from the road's surface to the underside of the deck). To make the room, the build lifts the bridge's road
and lowers the road below, each as far as its grade limits and its vertical radius allow; the finding means that the
two together could not make 4.5 m. The usual cause: the bridge's road and the road below meet at a junction close to
the crossing (or one junction holds both), so the one cannot rise without the other, and the short road between
them would have to be steeper than its limit. Another cause: approaches too short for the deck to rise and a road
below that cannot dip far enough within its own limits. The position is where the two lines cross. Move the junction
away from the crossing in the data, or accept it.

**`bridge_blocks_road`: "Bridge ... lies on the road ... below it: 7.0 m of the 33.6 m the road needs are under a solid part or past the end of the deck"**
A bridge crosses another road and no part of the install's catalog lets that road pass: the road needs more room along the
bridge than its opening has, within the straight room the part may slide in, and the panel grid, lengthened into the road
beside the bridge by what each end lacks (at most 15 m, a metre before another bridge, a tunnel or a dead end),
has none either. The usual cause is a wide road crossing a short bridge at a small
angle (the road's footprint is its width over the sine of the angle), or a crossing close to the end of the bridge.
The position is where the two lines cross and the number is how much of what the road needs (its footprint, margins,
skew and, for panels and plain decks, the cutting's walls) is under a solid part or outside the deck. The build keeps
the placement with the least missing. Straighten the crossing in the data or accept it; bending the road below so that
it crosses squarely is a later task. A road below that the placement laid away from the deck (a bend too tight for the
pieces) is not reported; one whose placed pieces run under the deck is, wherever its OpenStreetMap line crosses.

**`bridge_buried`: "The ground under bridge ... is 1.3 m above the underside of its deck at 7 places, held by the road ..."**
After the terrain was shaped, ground in the deck of a bridge is higher than the underside of the deck (its height less
what hangs below it there; the metre of air the cut aims at and the foot of what stands are not counted) by more than
0.1 m, or, within the end guard of a free end of the bridge (a cell along the deck, a little more for a deck turned
against the grid; the whole of a deck shorter than two guards), higher than the deck's surface. The message says which
reference its number is above ("above the deck" in the guard, "above the underside of its deck" beyond it). The cut never changes the core of a road that is not the bridge's own, so a road that runs
under the deck (or an arm of a junction next to a lengthened deck end, or a level patch where roads meet) keeps its
ground and it sticks into the deck (inside the end guard only a core does: the shoulder ring of any road takes at most the deck's surface there). The message names the road or patch that holds it; "no road" means that nothing
holds it and the ground was not cut there; "the bed of a railway or the ground shaped beside it" means that no road
holds it but the ground a railway shaped. The position
is the vertex with the most ground above the reference. Move the other road in the data. Nothing in the project sets a
road's or a bridge's height, so where the holder is the bridge's own road, or the other road cannot be moved, the build
leaves it as it is: look at the place in the game and report it with the way id.

**`bridge_post_floats`: "The posts of bridge ... stand 4.0 m above the ground at the furthest (0.5 m is allowed)"**
A post, pier or wall foot of a bridge model is more than 0.5 m above the shaped ground, so the model hangs in the air
there. The choice of `bridge_wood_25` looks at the original ground; this finding looks at the ground after the shaping
under the deck as it was placed (with the height the road got). The position is the sample furthest from the ground.
Use a bridge that does not stand on the ground (a panel grid).

**`bridge_deck_far_from_ground` (warning): "The deck of bridge ... ends 45.0 m above the ground; 30.0 m is the most it can stand there"**
An end of a bridge's deck, where the road goes on, stands higher above the original ground than the bridge can stand
there. For a bridge model the limit is the earthwork allowance of the road at that place (as for `road_far_from_ground`:
30 m on gentle ground, up to 100 m on a steep side slope). For a panel grid it is what hangs below the panel plus 3 m
(a grid has no posts and rests on its ends), plus the clearance it keeps over a road or railway under it (4.5 m over a
road, 5.5 m for a road bridge over a railway). The joint of two parts of one bridge is no end, so a high viaduct whose ends
sit on the ground is not reported, and a deck below the ground is `bridge_buried`. The message gives the bridge, how high
its end is and the limit; the position is that end, the one furthest over its limit. It usually means that the height
of the deck comes from something that is not there (a deck joined from bridges that do not meet, a junction held far
off its ground): look at the bridge and the roads around it in the game or the map, and report it with the way id.
The build is not changed by it. Only the build reports it, not the GUI or the MCP tools.

**`bridge_painted` (information): "Bridge 1473315803 is not built: its way is a driveway or parking aisle that joins no two roads, or a demanding mountain hiking trail, ..."**
A bridge that a car takes in OpenStreetMap is only painted on the ground, because its way is a driveway or a parking aisle that
joins no two roads, or a track that a demanding grade (`sac_scale=demanding_mountain_hiking`) makes a trail. A grade of
`hiking` or `mountain_hiking` does not do that: such a track is the road its other tags make it. Such an aisle leads to a
yard, lies in a car park or other lot, or comes back to a place that the roads reach by a short way themselves (300 m, or
three times the way over the bridge). The number is the OpenStreetMap way, the position its middle. If you want a road
there, draw it in the editor with a bridge, or take the tag `service` or `sac_scale` off the way in `edits/ways.toml`.
Footbridges are not told. Only the build reports it, not the GUI or the MCP tools.

**`bridge_clearance_implausible` (warning): "A bridge clears the road below by 255.0 m, more than the 34.5 m a deck over it can"**
A bridge clears the road or line below it by more than it should (4.5 m over a road, more over a railway) plus 30 m, the
smallest earthwork allowance. No road lies that far under a real deck: the height solve was given a deck or a crossing
that is not there. The position is where the two lines cross. Look at the bridge and the roads around it and report it
with the way ids. The build is not changed by it. Only the build reports it, not the GUI or the MCP tools.

**`road_roundabout_collapsed`, `road_loop_collapsed`, `road_sidepath_dropped`, `road_stub_dropped`, `road_island_collapsed`, `road_island_kept`, `road_bypass_dropped`, `road_bypass_kept`, `road_carriageways_merged`, `road_carriageways_kept`, `road_join_squared`, `road_join_not_squared`, `road_junctions_merged`, `road_junctions_not_merged`, `bridge_approach_made` (information)**
The build changed the road graph on purpose and says where: a roundabout smaller than 10 m on the map, or tighter than the
tightest arc of its surface, became a plain crossing, a turning loop of the same size (a road that returns to its own node)
was left out and the road runs on to its centre, a part of a road that runs beside a road of higher rank, a short dead end or a junction next to another was
left out or merged, or a junction was moved off the end of a bridge. Nothing to do; look at the place if the result is
not what you want and change the data (OpenStreetMap) there. The position is the place of the change. For
`road_sidepath_dropped` the message names the stretch, the road it runs beside and the length of the part that was left out
(the `road-analysis` example also lists the roads that were joined to the road instead, and the candidates that stayed with
the reason `clear`, `crosses`, `would_disconnect`, `would_split`, `loops_back` or `held` (a road line marked `naves:keep=yes`
is never removed, cut or moved by the clean-up)); for
`road_stub_dropped` the message names the stretch and its length (a dead end shorter than 6 m that is not drivable, or
shorter than its own width); for `road_junctions_merged` it names the junction that stays and those that went into it (nodes
of the data, joined by a stretch shorter than 6 m, all within 12 m of each other). `road_junctions_not_merged` names the close
junctions that were left as they are and why (a roundabout among them, two bridge ends or junctions next to them, a longer
road between them, a straightened road that would cross another road, too wide a group, or junctions that a merge itself brought
closer than 6 m). A second pass for pairs of junctions 6 to 12.5 m apart (staggered junctions, which cannot both get a
junction piece) uses the same two findings. Its reasons
for leaving a pair are `cluster` (a junction is in more than one such pair), `arms` (the merged junction would have more than four
arms), `through` (the road between the two junctions runs on through both of them, a staggered crossing of a road, and
they are more than 10 m apart; where it is the side road of a T at one of them the full 12.5 m apply) and `bend` (a road
would turn by more than 30 degrees where it is re-aimed), besides the reasons above. `road_island_collapsed` says that the roads around a traffic island, a slip road drawn as a triangle at a junction, are one
junction now: the message gives the area of the island, the number of arms, the stretches that are not placed and the
largest move of a junction. `road_island_kept` names the roads around an island that stayed as drawn and why (for
instance a held road, a bridge end, a move that would cross another road or split the network, `rounds`: other
islands next to it took all the rounds the step makes, or `no_spine`: the whole outline is one road, so there is no
road to keep and none to drop). A road line marked `naves:keep=yes` keeps the place as drawn.
`road_bypass_dropped` says that a short loop that leaves a road and comes back to the same road further on, with
nothing else on it, is not placed: the message names the loop's stretches, its length (at most 80 m), the road it
leaves and how far along that road it comes back (never more than the loop is long); every point of the loop lies within
30 m of that road (15 m if the loop is nearly as long as that road), and the better road is never the one that is left out. A loop that passes under its own road
in a tunnel goes with its tunnel. `road_bypass_kept` names a loop that passed those tests and stayed, with the reason:
`fixed_roads` (a bridge, a roundabout or a held road, `naves:keep=yes`, is on it), `lot_entry` (a lot's access road
starts inside it), `higher_road` (the road beside it is of a lower rank), `twin_way` (the loop is nearly as long as the road beside it and
lies more than 15 m from it: the two are the sides of a block) or `would_split`.
`road_join_squared` and `road_join_not_squared`
are about a side road that meets a through road at a flat angle (outside 70 to 110 degrees) where a junction piece
would not fit. `road_join_squared` says that the end of the side road is bent by one arc of the tightest curve of its
surface followed by a short straight stretch at a right angle to the through road (so that the T piece, which is judged 12.5 m out along the side road, fits), and by how far the junction moved along the through
road (at most 30 m, the straight stretch included). `road_join_not_squared` names the road and why it stayed:
`through_not_straight` (the through road turns by 10 degrees or more, or is not straight where the arc ends),
`fixed_roads` (a held road, a bridge, a tunnel or a roundabout would have to change), `no_arc` (the surface has no
curve piece), `too_far` (the junction would move more than 30 m: angles under about 21 degrees at the 10 m curve), `too_short` or
`side_not_straight` (the side road is shorter than the bend or not straight up to it, or the through road ends less than 6.25 m behind the new junction), `junction_near` (the new
junction would be within 12.5 m of another or of the end of a bridge), `would_cross` (the arc would cross a third
road) or `loop`. `roads.simplify.joins_squared` and `joins_not_squared` in `build/report.json` count them.
`road_carriageways_merged` and `road_carriageways_kept` (the step is switched off in this release, so they do not appear
yet) are about a divided road drawn as two one-way roads that run against each other within 20 m for at least 30 m and
leave less than a terrain cell between their pieces somewhere. `road_carriageways_merged` says that the two are one
two-way road on the middle line between them now (the stretches of both sides, the length, the largest move, and the piece of a cross road between the two
carriageways that is gone); side roads from both sides meet in one crossing. Two bridges (or tunnels) become one only if they are twins: the same layer, at most
16 m apart, parallel within 15 degrees, and at least 80 % of each deck has the other beside it. `road_carriageways_kept`
names a pair that stayed as drawn and why: `mixed_bridge` (a bridge or tunnel on one side only), `bridges_apart` (decks
that are no twins), `deck_end` (a bridge or tunnel of another road ends at a junction that would move), `would_cross` (a re-aimed road would cross a road it did not cross), `held` (a
road marked `naves:keep=yes` or a roundabout at the pair would have to move), `would_split` (a part of the road network
would be cut off), `not_a_path` (a side is no single line of roads) or `ends_apart` (the two sides run beside each other in
more than one place, with a gap between, so there is no one run). Where the two sides part (the median widens beyond 20 m or
the roads turn away from each other) the merged road ends in one new junction and the roads that go on are joined to it. A map imported before one-way tags were kept has no directions: refresh the
import; once the step is switched on, the build logs that it found no one-way road besides roundabouts and main roads (motorway, trunk, primary).
The points of a line that were merged because they lay closer than 0.5 m are not a finding; the
`road-analysis` example lists each (`CLEAN speck`).

**`road_curve_planned` (information), `road_curve_not_planned` (warning)**
Road planning (switched off in this release, so these two findings do not appear) found a curve tighter than the
tightest curve piece of its road type. For `road_curve_planned` the zone was re-routed; the message names the
stretches, the radius before and after, how far the route strays from the drawn line and, when the route needed a
raised grade limit, how many points steeper than drawn it is (the points compare the zone's **steepest profile
step** with its **mean drawn grade**, so the figure is cut at zero when a route found at a raised limit is still
not steeper than the drawn mean — the relaxation may have only tried, or been for a budget that ran out).
`planned_grade` in the report is the **steepest step of
the planned road's profile**, not the mean rise between the zone's ends (that is `drawn_grade`): a route that is
longer than the drawn line can ride at the type's aim while its rise stays near the drawn rise. For
`road_curve_not_planned` the zone either kept the line OpenStreetMap draws (the message gives the reason and the
radius the curve has, the drawn one) or is **partly planned** — part of it moved and the message says so, with
the tighter of the drawn and the planned radius, so a kept bend cannot hide behind the planned legs' radius. The reason is `no_route` (no route was found), `held` (a junction, a dead end, the end of a deck or the cut
of a closed loop left no room, or the zone touches a line drawn by hand with `naves:keep=yes`: detail `drawn`, see
[the project file](project-file.md)), `blocked_by_water` (a route exists only through water) or `blocked_by_road` (a route
exists only into another road's earthwork, or the route came too near an earlier planned one and was reverted). The
report gives the candidate the bend is for: `plate` (a concrete plate can build it) for `held` and `no_route`,
`curved_bridge` for `blocked_by_water`, and none for `blocked_by_road` or a planned zone. A route planned with a raised
grade limit is still within its type's ceiling; look at the place and change the data (OpenStreetMap) if the result is
not what you want. The stage has its own zone list in `roads.planning` of `build/report.json`.

**`road_curve_widened` (information), `road_curve_too_tight` (warning)**
The smoothing of the road lines (switched off in this release, so these two findings do not appear) found a curve tighter than the tightest curve piece of its road type. For
`road_curve_widened` it was widened outward (an open corner, a turn of up to 120 degrees, may be cut inward instead)
to the radius of the piece; the message names the stretches, the radius before and after and the furthest move, which
can be several metres, and the position is the tightest point of the curve. A widened curve may end a little under
the wanted radius; the zone is then in `roads.smoothing.zones` of `build/report.json` with `reached: false`. For
`road_curve_too_tight` the curve could not be widened to 90 % of the wanted radius, or widening it would have put the
road in water (`blocked_by_water` in the report), so the road keeps the line OpenStreetMap draws and **cannot be built
as a curve**: the pieces will leave a kink or a gap there. Curves within 25 m of a bridge end are not widened at all.
Look at the place; change the data (OpenStreetMap) so that the curve is wider or has a junction.

**`lot_smoothed`, `lot_surface_only`, `lot_excluded` (information)**
The lot stage says what became of every lot. `lot_smoothed`
names the form (a plane or a quadratic), the surface class and the largest move of the ground; `lot_surface_only` names
the reason: `street_side` (a strip along a street) or `no_vertex` (fewer than three terrain vertices inside, too small
for the grid to shape); `lot_excluded` names `not_at_ground` (underground, multi-storey, rooftop, a building, another
`layer`) or `in_water` (more than half of it in water). The position is the lot's centre. Nothing to fix.

**`lot_steep` (warning), `lot_move_limited` (warning)**
A smoothed lot whose slope at its 95th percentile is above `LOT_STEEP` (20 %, the largest fall across a road a vehicle
can take) keeps that slope: the surface follows the lie of the land, and the lot is painted like any other (terraces
are not built). A lot whose group's surface would move a terrain vertex by more than `LOT_MAX_MOVE_M` (3 m) is not
clipped vertex by vertex, which would bring back the local height changes the surface is there to remove; instead the
group's whole change is scaled by one factor (λ), which the message names, so the lot is smoothed less than it could
be. Both are places to look at in the game; nothing in the project sets heights.

**`road_in_lot_dropped` (information)**
A road stretch inside a lot is not built, or an access road is cut at the lot's edge; the message names the stretch,
the lot and the metres. A vehicle drives across the lot instead. An access road whose remainder behind the cut the
placement drops (shorter than half a road piece is wide, or ending under other roads) is reported as lost: the lot has
no entry there, the road is not built, and the build's lot line counts it (`1 entry lost`).

**What a lot can still show.** A road that lies on a lot reports `road_conflict` once the road's centre and the lot's
surface at the road's edge differ by more than 0.3 m; with a flat cross-section that is a cross slope above 0.6 m
divided by the road's width (about 6 % for a 10 m wide road, 8.6 % for a 7 m wide one), so a steep lot produces such
findings for nearly every road over it: they are real faces at the road's uphill edge, not mistakes in the data. The
road-lot finding is counted once per road, lot and 50 m square, at the worst place in the square, so one place next to
a square boundary can give two records and a long parallel road gives one per 50 m. A dead end that reaches less than
4 m into a lot is not cut: it keeps a step of about half the difference between the lot's surface and the ground, and
the place usually reports a `road_conflict` at least that large nearby (the square keeps its worst record, so a
boundary between the end and the lot's edge can take that record to the neighbouring square). A street directly beside
a lot is not pulled to the lot: where the lot's surface differs from the street by more than 0.3 m at the street's
edge, the difference stays as a face and is reported (`road_conflict`). Ground you shaped by hand that a lot covers is
kept too: where the lot's surface differs from it by more than 0.3 m, the lot is reported once per 50 m square ("A lot
meets ground you shaped by hand ...").

**Other road findings: `road_not_drivable`, `path_too_steep`, `road_in_water`, `earthworks_capped`, `orphaned_edit`, `join_without_junction`, `tunnel_omitted`, `tunnel_made_underpass`, `bridge_levelled`, `bridge_culverted`, `ramp_dropped`, `road_duplicate_dropped`**
Each finding names its rule and a position in map metres. `road_not_drivable` is explained above (steeper or more tilted
than a vehicle manages) and `path_too_steep` is a path that is too steep to walk. `road_in_water` is a road piece
standing in a water area of OpenStreetMap, or, with the water built, a road or lot that a laid water surface
covers: the water of a river, stream or lake stands more than 5 cm over the finished ground between the road's edges (its
outermost 15 % on either side count from 0.3 m of water on, so a wet verge is no finding). It is told once for each stretch of road under
water, at its deepest place, with its length and depth ("The road ... lies under the water of ... over 12 m, 0.3 m deep at
the worst place"); a lot with its area, from 4 m² on. A road at a ford is under the water on purpose and is reported only
where the water over it gets more than 0.75 m deep. A road that stays more than 0.25 m above the bed of its ford is told
as `road_in_water` too, with a message that says so, and so is a ford whose water came down for another road.
A road, a lot and a track keep the ground they stand on, with one terrain cell on either side: no bed, bank or lake is
dug or held there, so a stream drawn close beside a road ends at the road's shoulder and gets narrower, and one drawn under
it shows no water there. Only a ford and the ground under a bridge are the water's.
The water also comes down for a road, lot or track that lies below it, a river or stream by at most 2 m and a lake by at
most 1 m ([water](water.md#beside-roads-tracks-and-lots)). What is still told lies deeper than that, or beside the end of a
bridge; draw the road or the water apart in OpenStreetMap, or shape the ground by hand.
`rail_in_water` tells the same of a track, and also a track whose height is below the bank top beside it, because a track
is never raised for water. A road that runs beside a river or stream without crossing it
is held at or above the bank top, and no higher above it than the slope to the bank takes; this gives way to the road's own
limits (the joint height solve only; the grid height solve does not do this). Ground you shaped in the *Finish* stage wins over a bed
where both hold a vertex, and such a place is still reported as yours; ground of the *Ground* stage is what roads and water are
shaped into, so a river digs its bed through a mound you put in its way there. `earthworks_capped` a place where the earthworks stop at their cap and leave a step (reported once
per square), `orphaned_edit` an edit that outlived its object (the road it was made on was removed, replaced or moved to
another stretch), `join_without_junction` roads that all end at one point without a junction piece, `tunnel_omitted` a
tunnel that got no pieces, `tunnel_made_underpass` a tunnel of at most 40 m that a bridge crosses and that is built as
a plain road below that bridge (the message names the stretch and the bridge, and the finding stands where the two lines
cross; a tunnel under a bridge that is then levelled into a crossing with it is reported only as `bridge_levelled`),
`bridge_levelled` a bridge that stood less than 10 m above a road it crossed and is plain road there (see below),
`bridge_culverted` a bridge that stood less than 6 m above a small stream and is a fill with culvert pipes (see below),
`ramp_dropped` a ramp that a level crossing made unnecessary and that is not placed (see below), and `road_duplicate_dropped` the part of
a road that OpenStreetMap draws a second time under a higher road and that is not placed. None of them stops the build.

**`junction_angle_overlaid` (information)**
The game's junction pieces are all square: a straight road 12.5 m long with one or two side roads at right
angles. Where a side road leaves at less than 70 or more than 110 degrees, or the road it joins turns by 10
degrees or more within the piece, no piece is placed. The road of the better surface (of two alike, the
longer one) runs on and the other ends under its edge, as where the game has no piece for the two surfaces.
The message names the piece, the roads and both angles. Nothing to do; if the crossing should have a piece,
change the data (OpenStreetMap) so that the side road arrives square and the main road is straight for 6 m
either side.

**`overlay_end_shows`: "The end of road ... shows 0.8 m beyond the edge of the road it ends under: they meet at 20 degrees"**
Where two roads meet without a junction piece, the road that stops ends under the other one, with both corners of its
square end at least 1 m inside the other road's edge. The build searches the depth of the end and places it where
it shows least; when that is not zero, one corner shows beside the other road by the distance in the message, and
the message gives the angle at which the two roads meet. The road is placed anyway and can be driven. There are three
causes, and the angle is only the first:
- The roads meet at a flat angle and the other road is not much wider, so that no place hides both corners.
- The road is fitted at its other end to a junction piece. A start of such a part is not moved to another depth,
  because that would move its pieces off the piece's port, so it keeps the default depth and can show at any angle.
- The road arrives at the crossing: its last piece cannot be placed to the metre. The depths are searched on the
  road's own line in steps of 0.1 m and the part is fitted at the best of them and at the depths within 3 m of it in
  steps of 0.25 m, each fit also closed onto the cut, and the fitted end that shows least wins; an end that still
  shows is one that no fit of the road's pieces hides.

To fix it, make the side road arrive more nearly square where the angle is flat: the clean-up's square joins do that
where the main road is straight there; otherwise move the node in the data (OpenStreetMap). Or accept it. The
distance is never more than the half widths of the two roads added: an end that lies farther from the other road
does not lie under it and is reported as a `road_gap` instead ("does not reach the road it ends under", below).

A road whose surface has an end cap (`*_6konec`, which every surface in the game has) ends with it, as the official
maps do, and this finding does not report it: the cap is placed by the line at which its road is still visible (the
line at which its texture has faded to half, or the cap's fully faded edge for a dirt or gravel road, see
[Getting started](getting-started.md#roads), *Where the game has no junction piece for a pair of road types*), and that
line lies on the road it ends under. Its opaque part lying on that road is intended — the cap continues the road, it is
not a square edge — and the faded tail behind that line is nearly nothing. A cap whose visible end does not reach the
road at all is a `road_gap` instead ("does not reach the road it ends under", below), and a capped end that rises
through the road it ends under is `overlay_end_above` (below). Where the cap does not fit (a road too short before the
crossing, or a flat angle at which its 6.25 m cannot reach the road at all), the end is cut square and this finding
reports that square end as before.

**`overlay_end_above`: "The end of road ... lies 0.58 m above road ... that runs on over it"**
Where a road ends on a road that runs on and the game has no junction piece for the two (see
[Getting started](getting-started.md#roads), *Where the game has no junction piece for a pair of road types*), the ending road is held 5 cm under
the junction's plane, also at the edge of the top road's band, so that its last metres follow the plane and pass
under the road that runs on. This finding says that the height solve could not do that there: the surface of the
ending road where it leaves the band lies above the road that runs on, or less than 5 cm under it (the message then
gives how far under it is and that 5 cm is wanted), as "The end cap of road ..." where the road ends with its cap. A
capped end is read where the cap's road is still visible — the line at which the cap's texture has faded to half, or
the cap's fully faded edge for a dirt or gravel road — and not at its opaque edge, which lies on the road that runs on
by design, nor at the faded tail behind that line, whose alpha is nearly nothing. Two causes:
- The crossing's height is given instead of solved, which is what a level crossing of a bridge makes: the bridge's
  line holds the plane, and no joint is added at a band's edge there.
- The road has no plain piece at the band's edge to add a joint to (a bridge deck or a junction piece lies there), so
  only the hold at its end is left and its own grade between the two carries it up.

Only the road that runs on at the crossing is compared: a road of another level that passes nearby (a bridge over the
crossing, a road on the bank above it, more than 1.5 m from the plane; a levelled crossing joins roads up to 10 m
apart) is not it, and a road that leaves the other one's band far from the crossing runs alongside it rather than
ending on it, so it is not compared either.

Nothing in the project sets heights. Look at the place in the game and change the data (OpenStreetMap) if the crossing
should lie lower: move the crossing away from the levelled bridge, or give the two roads a course where the ground
under the crossing matches the plane. The road is drivable either way; this is about how the two surfaces meet.

**`ramp_dropped`: "The ramp 1234567 between 8901234 and 5678901 is not needed at the level crossing: dropped"**
A road tagged `highway=*_link` (a ramp or slip road) runs between the two roads of a level crossing — from a node on the
bridge's road to a node on the road it crossed, both within 300 m of the crossing — and the ramp's ends lie on those two
roads only: with the two roads meeting level there, the ramp that brought one of them up to the other has nothing left
to do and is not placed; the finding stands at the middle of its line. A chain of link ways counts as one ramp where the
parts follow each other. A ramp stays where a third road meets it at either end (it serves that road too), where any of
its stretches is held (`naves:keep=yes`), a bridge, a tunnel or a roundabout, and where no level crossing serves it.

**`bridge_levelled`: "Bridge 245085906 stood 4.2 m above the road 1234567 below it: the two meet in a level crossing"**
A road tagged as a bridge crosses another road and its line stands less than **10 m** above that road's original ground at
the crossing (the line between the original ground at the bridge's two ends, interpolated along it). The bridge is not an
overpass any more: both roads are cut at the crossing and meet in one ordinary junction, the bridge's road is built as
plain road on flattened ground, and the road below keeps level with it. Where the bridge's road ranks **at or above** the
road below (the order the junction height solve uses: asphalt before gravel, gravel before mud, and the finer asphalt
before the coarser), the bridge keeps its height and the lower road climbs or falls to it — the terrain is filled or cut
to meet it; where the road below ranks higher, the bridge comes down to that road's ground instead. Nothing in the project says how high a bridge
stands, only the terrain does, so look at the site: where the bridge really is above the road (a DEM that is too flat, a
road in a cutting that the DEM does not show), the crossing is what the terrain gives and the report is information, not
an error. Water under a bridge keeps it a bridge whatever its height, and so does a road 10 m or more below its line.

**`bridge_culverted`: "Bridge 245085906 stood 4.0 m above the stream: built as a fill with 5 culvert pipes"**
A road tagged as a bridge crosses only small water (a stream, ditch or drain of at most 2.5 m) and its line stands
less than **6 m** above the original ground at the water; there is no lower limit, a bridge level with the ground
counts. A bridge over the [upper course of a river](water.md#crossings) is the exception: it stays a bridge ("no culvert: ... is
the upper course of a river"). Every other one is not built as a bridge: the road is plain road on a fill, and the concrete pipes (as many as the fill is
wide, the number is in the message) carry the water under it. With the water on its map they lie in a row on the bed of the stream
([Crossings](water.md#crossings)). Without it the terrain is not cut for them: a pipe is scaled down
to the room under the road (never narrower than the stream), and the message then adds the scale ("... with 5 culvert
pipes at scale 0.80"). A pipe is placed only where it shows: its top must stand at least 0.3 m above the stream's
ground. Where it would lie buried (a bridge level with the ground or only a little above it, which the flat elevation
data makes the usual case) the road is still the fill but crosses the stream on the ground with no object, and the
message says "Bridge 245085906 stood too low above the stream for a pipe to show: built as a fill, the road crosses
the stream on the ground without a pipe". The build counts the pipes it lays on the finished ground: where the road was
built so much lower than planned that none shows, the message says "built as a fill; the road as built lies too low over
the stream for a pipe to show, so no pipe is laid". The preview in the GUI and the MCP tools, which do not lay pipes,
tells the planned number. Information, not an error; look at the site if the bridge was a real one, and tag the water
wider than 2.5 m, or remove it from the data, to keep a bridge there. A bridge 6 m or more above the stream keeps its
bridge. A bridge with water under it that is no culvert says why in its `fallback` list in `build/report.json`
("no culvert: it stands 7.1 m above the stream, a culvert needs less than 6 m").

A bridge with **nothing** underneath it in the data — no road below, no water, no gap of 10 m or more between its line
and the original ground under it — is plain road as well, on an embankment that the dips stage fills the ground up to. It
gets no model and no panels, and there is no finding for it (OpenStreetMap has many bridges over former railways and
filled-in cuttings). Tag the water or the road below in the data if the bridge is real, or remove the `bridge` tag.

**`road_gap` (warning)**
A road misses what it has to meet: the pieces end more than 0.5 m from a junction's port, a bridge's end or the road
it has to close on (the message gives the distance). A road on which **nothing could be placed** is reported too, also
when its end is free (a dead end or an end under another road): the message says "has no pieces", the distance is the
length of the part that has none, and the position is where the part starts. Typically the road turns away sharply
right behind a junction, so that no piece gets forward. A part shorter than the shortest piece is not reported. A part
that cannot be fitted no longer takes the rest of its road with it: the next part starts where the line is, so only the
part itself is reported. Look at the place; change the data (OpenStreetMap) so that the road does not turn away
within a few metres of a junction.

A road that ends under another road but stops **short of it** is reported as well: "The end of road ... does not
reach the road it ends under: 17.5 m short", at the end that was placed; the distance is that of the end from the edge
of the other road. A driver meets the end of the road before the other road. Look at the place; this is not the flat
angle of `overlay_end_shows`. A road that ends with its cap is measured at the cap's last visible line, not at its
faded tail: an asphalt or town cap whose texture fades out early stops visible a metre or more before the road it ends
under, and that is what this finding says. It happens where the part before the cap had to be fitted beside the line
(the cap then lands nearer than the search planned), and where the cap's 6.25 m are too short for the angle at which
the two roads meet.

**`bridge_end_at_junction` (warning)**
A junction lies on the end of a bridge and the build could not move it off the deck (the bridge is too short, a road
passes below the part that would be cut off, or there is no room). The bridge is left as it is. Move the junction
away from the bridge's end in the data (OpenStreetMap). A bridge that is **plain road** — an embankment or a fill, no
model and no panels — has no deck whose end a junction could sit on, so a junction on its end is no finding at all:
the level crossings of a low bridge and the ordinary junctions of a filled one are what the build makes on purpose.

**`bridge_end_step`: "The deck of bridge ... ends 1.1 m below the junction at (100, 200) it joins: nothing in the project sets heights, look at the site"**
A bridge's deck is level, and one end of it lies at a junction of the bridge's roads (or at the end of another road) that
the height solve put more than 0.5 m above or below it. The deck is held to one junction at the end that faces it; where
the junctions at its two ends want heights that differ (the ground under them differs, or the grade limits keep them
apart), the second end keeps what is left, and that is this finding; so does a deck that the clearance over a road below lifts
above the junction at its end. A vehicle meets a step, and the ground at the deck's end may stand in the lane. The position is the end of the deck;
the message says how far the deck is below or above, and names the junction (its position) or the road that ends there.
Where the road runs from a bridge deck through the patch of a junction of the bridge's roads, with no joint of its own there, the height solve gives it a joint where it enters the patch (and one where it leaves it) and holds those to the junction's plane, so the road climbs or descends from the level deck to the plane in a short ramp inside its family's grade ceiling (a break of the grade up to 10 % at a joint is allowed within 25 m of a deck end or a junction; a break over that is reported by `road_grade`). Only where no ramp is possible is there a step: the height difference is more than the ceiling allows over the length between the deck's end and the patch, or the joints the road has lie so near the patch (a joint within 4 m of where a new one would go is held to the plane instead) that only a bridge deck's end, which is level and cannot be held, is there (then the road is held to the plane by a pin on the line between the deck and its next joint, as before, and may give it up). The road is then below or above the plane where it crosses the patch: that is this finding, for every junction within 25 m of the patch that the road runs through, and its message names the junction (the message then reads "The road beyond the deck of bridge ... is 0.8 m below the plane of the junction at (6747, 7385) where it enters its patch"). Only a junction or a road that belongs to the bridge and ends at the deck's end is compared. A deck inside a chain of roads is compared with the junction's plane at its end if the junction is within its patch; if the junction lies a few metres beyond the patch (nearer this end than the deck's other end), the road beyond the deck is compared with the plane where it runs through the patch, and a ramp between the deck and the patch is not this finding (see `road_grade`). Nothing in the project sets
a road's or a bridge's height, so look at the site in the game and report it with the way id; or change the roads in the
data (OpenStreetMap): a bridge between two junctions on ground that differs by metres is the usual cause; moving one
junction away from the bridge's end gives the road room to take up the difference.

**`road_kink`: "Road ... meets its bridge 17.5 degrees off the deck's heading"**
The road reaches the end of an OpenStreetMap bridge, but its heading there differs from the deck's by more than
5 degrees, so a vehicle meets a corner at the bridge. The bridge's line turns at its node and the road before it had
no room for the straight lead that normally takes the turn (a junction, another bridge or a short road at the node).
Move the junction away from the bridge's end in the data, or accept it. Only the ends of bridges are checked.

**`bridge_not_built`: "Bridge ... (12 m) is plain road: the install has no concrete panels and no bridge model that fits it"**
An OpenStreetMap bridge longer than 3 m, or any bridge over a road, is built from a bridge model or a grid of concrete panels (see
[what a bridge is built from](getting-started.md#roads)). The DayZ Server install has no panels
(`dz\structures\roads\panels\` in `addons/structures_roads.pbo` could not be read, see the warnings) and no bridge
model of the road's surface that fits the bridge and its room, so the bridge is laid as an ordinary road. Check the
install (Steam: verify the files of DayZ Server). A bridge of at most 3 m that crosses no road is filled on purpose and is no finding.

**`bridge model ...: its Geometry LOD cannot be read ...`**
The thickness of a bridge deck is measured on the model; where a model cannot be read, the thickest deck of its type
(or of all bridge models) is used, and where no model can be read the clearance under bridges over roads is not
checked. Such a model is taken as open over its whole length, with no solid ends.

**`bridge model ...: its Geometry LOD has no faces` / `the faces of its Geometry LOD cannot be used (...)`**
What hangs below a deck is measured on the faces of the model's collision geometry. Without them the model is taken
as open over its whole length, as deep everywhere as its lowest point near the deck, with no solid ends.

**`bridge model ...: ... it is not used`**
A bridge model whose ports are missing, whose coordinates are not numbers or lie more than 1000 m out, whose ports
are less than 1 m or more than 200 m apart, or that cannot be read is left out; the roads get the other models.

**`... is not in the DayZ Server install: the models it holds are not used`, `the bridge part ... is not in the game's files`**
The Sakhal archive (`sakhal/addons/structures_sakhal.pbo`: two bridges and the grey pieces of the 7 m road), the industrial archive
(`addons/structures_industrial.pbo`) or one of the rail archives (`addons/structures_rail.pbo`,
`addons/structures_rail_bliss.pbo`) is missing, or a model in it; the build goes on without those parts. The rail
archives are read for the railways; a rail model that is read but cannot be measured is still named in the warnings.

**`the grey road piece ...: ... it is not used`, `...asf3sakhal_...: cannot be read, it is not used`**
A grey piece of the 7 m road that you placed by hand is damaged in the game's files or has not the shape of the brown
one of its name. Náves does not know its size then. Verify the files of the DayZ Server in Steam, or take the brown
piece (`asf3_*`) of the same name.

**`the grey road piece ..., which you placed by hand, is missing in the game's archive ...`**
The archive `sakhal/addons/structures_sakhal.pbo` is there, but does not hold this grey piece of the 7 m road (`asf3sakhal_*`).
Verify the files of the DayZ Server in Steam, or replace the piece by the brown one (`asf3_*`) of the same name.


**`edit_broken` (warning)**
A way in `edits/ways.toml` uses a node that has no position: no node edit in the file and no way of the OpenStreetMap
files has it, for example because the extract was replaced by a smaller one. The message names the way and the node.
The way is left out of the build; the rest builds. Draw the way again, or remove it from the file. The same finding
reports a shape of `edits/terrain.toml` that belongs to a way that is gone (`Terrain edit 3 belongs to way u3, which
is gone`); the shape changes nothing until you remove it or draw the way again. A bridge replacement of
`edits/objects.toml` with no bridge within 25 m of it is reported too (`Bridge replacement 2 finds no bridge within
25 m`): the bridge is built as the build makes it, and the entry stays in the file — move it onto a bridge, or remove
it.

**`edit_original_changed` (information)**
The OpenStreetMap original of a `modify` or `delete` in `edits/ways.toml` is not what it was when you made the edit, or
is not in the OpenStreetMap files any more (a refreshed OSM copy now keeps the `oneway` tag, so an edit of a way that has one reports this once). The edit is applied anyway (edits always win); the message names the way
and the position. Look at the place: if the change in OpenStreetMap is what you wanted, remove the edit.

**`edit_outside_map` (information)**
A way you drew or changed has none of its nodes on the map, for example after you moved the centre or made the map
smaller. It is kept in `edits/ways.toml` and not built; the message names the way. Move the map back or remove the
edit. A stroke or shape of `edits/terrain.toml` with nothing on the map is reported the same way (`Terrain edit 2 lies
outside the map`) and kept in the file, and so is a placed model or a bridge replacement of `edits/objects.toml`
(`Placed model 1 lies outside the map`): it is not built.

## Ground

**`ground_material_missing`: "... is not installed (...): snow is drawn with en_stones, rock is drawn with en_stones ..."**
The install has no surface pack (`surfaces_sakhal.pbo` in `sakhal/`, `surfaces_nasdara.pbo` in `nasdara/`) that the
climate's ground materials name, usually because the **Sakhal** or **Nasdara** DLC folder is not installed. The
classes the pack would draw are drawn with a texture that is installed: the Livonia material of the class, and where
that is a DLC surface itself (snow in every climate, sand in every climate) the material of the class's nearest class
— snow is drawn as rock (`en_stones`), sand as soil (`en_soil`). The map builds and looks right, only those classes
lose their own surface, and its `requiredAddons` names no pack that is not there. Install the game's DLC folders to get
the real snow and sand. The warning comes once per pack and says which surface every class got; without a known client
install (`DAYZ`) nothing is checked.

**`world_pack_missing`: "the cold climate inherits the world class Sakhal from the DZ_Worlds_Sakhal pack
(`sakhal/Addons/worlds_sakhal.ebo`), which this install does not have: the client will fail to load the world"**
The world class that gives a cold or a dry map its sky and its weather stages comes from the **Sakhal** or the
**Nasdara** DLC folder, and a client without that folder does not know the class: the map does not load there at all.
Install the game's DLC folders (they come with the game), or give the map `climate = "temperate"`, whose class
`Enoch` ships in the game's own `Addons/`. This is the harder half of `ground_material_missing` above: there the
ground classes lose their texture but the map works, here the world class is missing. The warning names the climate,
the folder and the addon, and is given once per build; without a known client install (`DAYZ`) nothing is checked.

A map that names snow or sand needs that pack on **every** player's client as well, not only on the machine it is built on: its `requiredAddons` lists the pack, and a client without it cannot load
the mod.

**The map is as warm as Chernarus although `climate = "cold"` or `"dry"`**
The weather and the temperatures of a map are chosen by the map's own mission script (`modded class MissionBase`,
`scripts/5_Mission/naves_climate.c` in the mod), not by its world class. Check that the game runs with the mod
(`-mod=@naves_<world>`, or the mod enabled on the server and by the client): without it the game does not know the
world's name and gives it Chernarus' weather. A second mod that replaces `MissionBase.InitialiseWorldData` is loaded
after ours and wins; and a `cfggameplay.json` with temperatures in it wins too, when the server sets
`enableCfgGameplayFile = 1`.

**`ground_class_merged` (information)**
A terrain tile has four material slots and each tile picks its own four ground classes, so a class that occurs on a
tile with four larger ones is drawn with the nearest class's material (its mask pixels take that slot, its colour on
the satellite image stays). `build/report.json` lists one entry per such class under `ground.merged`, with `share`,
the fraction of the map's mask pixels that changed slot. Nothing to do: the entry names the class and says how much of
the map it costs. Merging is the exception, so a large share means that what draws the class is worth a look.

**`ground edits in tile X,Y use more ground classes than a tile can draw: ... are drawn as the nearest class` (warning)**
A terrain tile has four material slots. The classes that your ground edits painted on a tile (at least 16 square
metres of the tile) are served first, so edits keep their own material. When an edited class is still left without
a slot (a fifth edited class, or an edit smaller than 16 square metres in a tile that already has four classes), it
is drawn with the material of its nearest class. The warning names the tile and these classes; `build/report.json` counts such tiles as `ground.ground_edit_merged`. Paint
fewer different classes in that tile, or accept the nearest material.

**`1 ground edit(s) in edits/ground.toml cover no cell of this map; they are kept in the file and apply again when
the map covers them` (warning)**
A stroke or area of `edits/ground.toml` has no cell of the map: it lies beyond the edge (after you moved the centre or
made the map smaller), or it is an area so small that it holds the centre of no ground cell. It is kept in the file and
changes nothing; move the map back, draw it again inside the map, or make the area wider. The build counts
them as `edits.ground_off_map` in `build/report.json`. Nothing is wrong with the map.

**`1 ground edit(s) in edits/ground.toml cannot be placed: a position cannot be projected; they are kept in the file
and are not applied` (warning)**
A position of a stroke or area of `edits/ground.toml` cannot be turned into a position on the map. The edit changes
nothing; the build counts it as `edits.ground_unprojected` in `build/report.json`. Draw it again: the editor writes
only positions that can be projected.

**`edits/ground.toml cannot be used: ...`**
The file of the ground edits is damaged (a hand edit, or a file from a newer Náves). The build stops on it; the map
in the GUI shows the ground without the edits, and the source layer names the problem. Fix the line the message
names, or remove the file to drop all ground edits.

## Navigation mesh

**`port 36533 is in use; is DayZ already running?`**
Another program holds the port of the navmesh data server, usually a DayZ client or a `DayZDiag` that is still
running. Only one game can run at a time. Stop it and run `naves navmesh` again, or point the command at a data
server of your own with `--server HOST[:PORT]`. A `Ctrl-C` stops a run's `DayZDiag` by itself, but a run that was
killed hard (`kill -9`, a crash) leaves it running: stop it with
`WINEPREFIX=<sandbox>/prefix/pfx "<Proton folder>/files/bin/wineserver" -k`, where the sandbox is the
`naves-navmesh.*` folder in the sandbox base (`/var/tmp` by default, or `NAVES_SANDBOX_BASE`).

**`<DayZ>/@naves_<world> exists and is not a symlink` / `... is a symlink to <elsewhere>`**
`naves navmesh` links the project's mod into the DayZ install while `DayZDiag` runs, and the link is never replaced
when something else is at that path. Move the folder, the file or the other link away (or point it back at
`<project>/build/@naves_<world>`) and run the command again. A link that a killed run left behind is reused by
itself, so a second run after an interruption needs nothing.

**`the navmesh data server at 127.0.0.1:36533 did not answer steadily within 300 s (...)`**
`DayZDiag` started but never served the mesh three times in a row. The message quotes the end of the last RPT (or of
the console log) and names the sandbox that was kept, because it holds the full log: `<sandbox>/diag.log` and
`<sandbox>/profiles/*.RPT`. The first run with a fresh Wine prefix takes longer than the ten to fifteen seconds a
later run needs; raise `--start-timeout`. See [Navigation mesh](navmesh.md) for the server config `DayZDiag` needs.

## Server mission

**`source mission not found: .../dayzOffline.enoch`**
The mission is built from the `dayzOffline.enoch` folder of the DayZ server install. Install *DayZ Server*
from Steam (Tools) or set `DAYZ_SERVER` to its folder.

**`... already exists`**
The target mission folder is there already. A build removes its output folders first; if you call the
mission step yourself, remove the old folder.

## Mods

**`the model <path> is in no archive of the game or of the chosen mods that can be read; the mod <name> (Workshop <id>) is missing: ...`**
A model of the map is in neither the game nor a mod that Náves can read, while a chosen mod is missing, gives no
models or cannot be read completely (a damaged archive, for example; the message says which); the message names each
such mod. Náves cannot know whose the model is. Subscribe to the mod at the address in
the message and let Steam finish the download (for a mod from a folder, set the
[mods folder](settings.md#models) and put the folder there). If the mod is gone for good, delete or replace the models
taken from it and remove the mod from [`[[mods]]`](project-file.md#mods).

**`... the model <path> is in no archive of the game or of the chosen mods; the mod it comes from may be missing`**
Every chosen mod is there and can be read, and none holds the model: choose the mod it comes from in the project settings.

## The game

**`a map of 6400 m with grid.terrain_size = 2048 has terrain cells of 3.125 m; the DayZ client crashes unless they are 4 to 16 m long ...`**
`naves build` refuses a grid whose terrain cells are shorter than 4 m or longer than 16 m: the game client would load
the world and crash a few seconds after the player enters it (an access violation reading address `0xa0`). Set the
`terrain_size` the message names, or make the map wider (`area.real_extent_m` or `scale.horizontal`); the limits per
grid are in [the grid](project-file.md#grid).
