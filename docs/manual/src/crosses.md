<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Crosses

Most mountains of Europe carry a summit cross, and nearly every village has its wayside cross or its shrine. Náves
builds them from OpenStreetMap: a straight cross on the summits, one of the game's calvaries for a
`historic=wayside_cross` or `historic=wayside_shrine`. The stage is on; `[crosses] build = false` in `naves.toml` turns
it off ([Project file](project-file.md#crosses)).

## Which summits get a cross

A `natural=peak` gets one when OpenStreetMap says so, and a `man_made=cross` point always stands. A cross point within
120 m (real metres, before the map's scale) of a summit, or on the summit itself, *is* that summit's cross, so there is one
cross and not two. A point that is a `man_made=cross` and a wayside cross or shrine too is a summit's cross near a summit,
and a wayside cross elsewhere.

A summit that says nothing gets a cross only where crosses are common in the data of this map: at least five summits
show one, and they are at least a tenth of the named summits. And only a summit that has a `name`, that is prominent (its
place stands 30 m or more over the mean height of the ring of 300 m around it) and that has no higher summit and none
with a cross of its own within 300 m. There is no list of countries or regions: the data of the map decides. A map of a region where
nobody maps summit crosses gets none it does not show.

`summit:cross=no` says there is no cross, and a `man_made=cross` near such a summit is not its cross: it stands where it
is mapped, on its own.

## Where a cross stands

A summit cross stands at the highest place of the built terrain within 60 m of the mapped place, but not on or within
4 m of a road, a rail bed, a building, a water bank, a lot or another cross, and not on a path. A `man_made=cross` that belongs to no
summit stands where it is mapped, or at the nearest free place. A summit whose highest places are all taken gets no cross,
and the report counts it.

A wayside cross or shrine stands where it is mapped. One that stands on a road or a path moves 1.5 m beside its edge and
faces it, on the other side where its own is taken by another road or a railway, and at a fork at the nearest place between the
roads. One that would reach onto a way, a railway, a building's wall or another cross moves to the nearest free place. One that cannot step beside it within 15 m is left out and counted. It is not built inside a building or in
water. A cross or shrine drawn as a `building` belongs to the [buildings](buildings.md), not here.

## How big, and which way it faces

A summit cross takes the `height` of OpenStreetMap where that is a sane size of a cross (1 to 12 m), times the map's
[height scale](project-file.md#scale), and never stands under 2 m. Otherwise it is 2 to 3 m, and 4 to 4.5 m for the
summits that stand 150 m or more over their ring and are among the highest tenth of the map's named summits. A wayside
cross and a shrine are at their own size.

It faces the nearest road or path within 150 m, else down the steepest side, and stands north on flat ground. Its foot is
set a tenth of its scale into the ground, so that no edge shows.

## The ground around a cross

No plant, no forest object and no rock of Náves' own stages stands within 3 m of a cross, and two to four small stones of
the [rock stage](vegetation.md#rocks) lie at its foot — none of them when the rocks are off. The terrain is not changed:
a level place under a cross comes with the rocks.

## The models, and what happens without them

A summit cross is the game's `Cemetery_SmallCross`, scaled to the size the map asks for; a wayside cross is one of the
three `Misc_Calvary` models, at their own size. Náves looks them up in the DayZ install, in any letter case. Without the
straight cross no summit cross is built; the wayside crosses and shrines need all three calvaries, so that none of them is
built when one is missing. The build says so once, naming the models, and your edits that need such a model wait. A game update
that changed the size of one of them is an error, as it is for the rocks: the build stands them on the ground by the
numbers it measured.

The models of the crosses are in the game's own `structures` and `structures_bliss` archives, which the build names in
the `requiredAddons` of the mission's `config.cpp` when it places a cross.

## In the report and in the editor

`build/report.json` has a section `crosses` with `summit_shown` (summits whose cross OpenStreetMap shows, by a tag or by a
point beside them), `summit_assumed` (crosses that are there because crosses are common on the map), `wayside_cross`,
`wayside_shrine`, `left_out` (places that no cross could stand on, or that were too far from their road to step beside it)
and `stones`. A map without a cross has no section, as a build without the stage.

Every cross has an id of its own (`cross/node/1234/0`), so that it is moved, turned, replaced, deleted and reset in the
editor like the other objects the build places, and its edits are kept in `edits/objects.toml`. The stones at the foot of
a cross are slots of the cross's id. A cross you moved or replaced stays when OpenStreetMap no longer has it, and the
findings list its edit; a moved summit cross is then 2 m tall.
