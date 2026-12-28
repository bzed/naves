<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Power lines

> **Not switched on yet.** The power line stage is built, but it is off in this version (`POWER_ENABLED` is `false`
> in the code): a build places no poles, towers or wires, and the map is what it was without the stage. The edits of
> poles and towers in `edits/objects.toml`, if a project has any, wait in the file, and the build says how many. This page
> documents what the stage does.

Náves builds the power lines that OpenStreetMap has, with the poles, towers and wires of the game. It places them after the
roads, rails, waterways and lots, on the finished terrain. No road, rail or river moves for a pole, and the terrain
is not changed.

All distances on this page are metres on the map. At a horizontal scale of 1:2, 90 m on the map are 180 m in
reality. Poles and towers keep their size at every scale.

## What is built

| OpenStreetMap | What you get |
|---|---|
| `power=minor_line` | wooden poles and three wires |
| `power=line` (high voltage), at any voltage | steel towers, six wires on the arms and an earth wire at the top |
| `power=cable`, substations, transformers, power plants | nothing |

There is nothing to set in the project. Lines come only from OpenStreetMap: Náves does not guess connections to
houses. One wire of each span draws the line on the map in the game. The numbers of circuits and wires that
OpenStreetMap may give are not looked at: every `power=line` gets the same tower.

## Where the poles and towers stand

A pole of a small line, or a tower of a high-voltage line, stands at:

- every node that OpenStreetMap tags as `power=pole` or `power=tower`;
- every end of a line, and every place where lines meet;
- every bend: where the line has turned by more than 5 degrees since the last pole, so a long curve gets poles too.

Then:

- **Long spans of small lines are divided.** A span over 90 m gets added poles at equal distances. **No tower is
  added for length**: a high-voltage line keeps the towers of OpenStreetMap, however far apart.
- **Crowded poles and towers are left out.** A mapped one on a straight stretch goes if both its spans are under 20 m.
- **At the map edge** a line is cut 1 m inside the map. It gets no pole or tower at the cut if another one is within
  20 m. A line with only one left is not built.

The poles are the game's wooden ones: the plain pole on a straight line, the end pole (with its transformer) where
a line ends, and the joint pole where three lines meet. The through line hangs on the joint pole's lower arm and the
branch on the upper one. Where four or more lines meet, the two straightest run through one pole and each other
line ends on an end pole of its own 3 m away. Where a small line meets a `power=line`, it ends on an end pole 6 m
short of the meeting point.

There is one tower for all cases: straight runs, bends and ends. Where three or more high-voltage lines meet, the two
straightest run through one tower and every other line ends on a tower of its own 12 m away. The wires of these towers
are not joined to each other. At one place at most 32 line ends are built.

A line that leaves such a place at a small angle to another one gets its tower further out, so that it stands clear of
the other line's wires: about 18 m at 20 degrees, at most 60 m. Where the line bends close to the meeting point, the
angle is that towards the first point of the line that is farther away than the tower; the points before it are left
out. Below about 6 degrees even that is not enough: the
line may get no wires (finding `power_span_without_wires`), and the other line's wires may run through its tower
(finding [`power_wire_through_tower`](troubleshooting.md#power-lines)).

Poles and towers stand upright, face the middle of the two directions of their line, and their foot is on the lowest
ground under them.

### Poles and towers that are in the way

A pole or tower keeps 1 m plus half its own base away from roads, paths, lots, bridge decks, airfields, buildings and models
you placed, 3 m from a rail bed, and it does not stand in water. The wires may run over buildings: with the building
stage on, a wire keeps 1 m above the roof of a building that stands ([Buildings](buildings.md)), and a span that cannot
keep it may get no wires. A pole that is in the way is moved:

1. with the road, where the line runs beside a road: it stays on its side of the road, also when the build moved
   the road;
2. else along the line, up to a third of the span;
3. else to the side, up to 4 m.

A move keeps both spans at 90 m where it can. If there is no such place, the pole is left out when its neighbours
are then at most 90 m apart. Failing that, spans of up to 126 m are accepted, by a move or by leaving the pole out.
A tower is moved in the same way, keeping both spans at 300 m at most (a span that is longer already may grow by
1 m, so that the tower can step aside). If there is no such place, the tower is left out when its neighbours are then
at most 300 m apart.
If nothing works, the line ends there with an end pole or tower on each side, and the build reports
[`power_line_interrupted`](troubleshooting.md#power-lines). Ends, joints and those at the map edge are never left
out.

## How high the wires hang

The wires of a small line run from pole to pole with the sag of the game's model: about 0.8 m on a span of 50 m and
1.5 m on 90 m. The wires between towers sag 1.5 % of the span (4.5 m at 300 m); over 100 m each is a chain of pieces
on one smooth curve. The lowest point of the wire is checked along the whole span:

| Under the wire | Least height |
|---|---|
| road, track (a path wider than 2 m), lot, bridge deck | 6 m |
| rail | 7 m |
| ground, narrow path, water | 5 m |
| another power line | 1 m between the wires |

The wooden pole carries its wires 9.2 m up (7.4 m on the lower arm of the joint pole), so on flat ground there is
room. Where the height is missing, the build tries to move one of the two poles along the line, to add a pole, or to
use a taller pole (10.9 m) on both sides. If nothing helps, the span gets **no wires** and the build reports
[`power_span_without_wires`](troubleshooting.md#power-lines). A missing wire is better than one that stops a truck.

On flat ground the lowest wire of a tower line hangs 7.8 m up at 300 m. Where the height is missing, the build tries
to move one of the two towers along the line, then to add **one** tower in the span. There is no taller tower: if that
does not help, the span gets no wires.

Of two spans that cross too closely, the one of the lower voltage loses its wires (a small line under a high-voltage
line), else the shorter one.

## Power lines in the forest

With the power line stage on, [trees are kept](vegetation.md#power-lines-and-the-crown-rule)
off the lines as they are built: no crown hangs over the wires of a small line, and a high-voltage line has a strip
of 15 m to each side.

## Editing poles and towers

Poles and towers are objects of the build like road pieces: you can move, turn, replace and delete them (a replaced one is not moved or turned as well) in the
[editor](gui.md#changing-what-the-build-made) or with the MCP tool `object_edit`. Wires cannot be edited; they are
made after your edits, from the poles as they stand then.

- A **moved** pole takes its wires along. It goes on facing its lines unless you turned it.
- A **deleted** pole lets its two neighbours connect, if they are at most 126 m apart; else the line is
  interrupted there. A deleted tower lets its neighbours connect at any distance; if the wires then hang too low, the
  build says so. Deleting a joint pole or tower interrupts all its lines; deleting an end one removes its span.
- A **replaced** pole keeps its wires only if the new model is one of the game's wooden power poles
  (`Power_Pole_Wood5`, its `_End` and `_J` variants, `Power_Pole_Wood4_A`). With any other model the line is
  interrupted there. A tower keeps its wires only as a `Power_HV_Tower`.
- Your edit never moves another pole or tower. If a wire hangs too low **because of your edit**, it is built all the same
  and reported as [`power_wire_low`](troubleshooting.md#power-lines). Look at it and decide.

An edit of a pole finds its pole by name, also when the build has since chosen another of the pole models for it.
An edit whose pole no longer exists places nothing and is reported as `orphaned_edit`.

## The report

`build/report.json` gets a `power` section:

| Key | Meaning |
|---|---|
| `length_m` | the length of all spans |
| `poles` | the poles and towers that stand |
| `added` | those added to divide a span or to hold wires up |
| `moved` | those that do not stand where OpenStreetMap has them |
| `dropped` | the poles and towers a line asked for that were not placed (your deletions are not counted) |
| `wires` | the wire pieces: three per span of a small line; seven per span of a high-voltage line, each one piece up to 100 m and a chain beyond |
| `spans_without_wires` | the spans that got no wires |
| `interruptions` | the places where a line is interrupted |

The findings are listed under [Power lines](troubleshooting.md#power-lines) in Troubleshooting.

## The game's files

The poles, towers and wires are the game's own models. The build reads their sizes from the DayZ Server install,
the wooden poles from `addons/structures_industrial_bliss.pbo` and the tower from
`addons/structures_industrial.pbo`, and stops with a message that names the model if one is missing or no longer has
the expected size (a game update). The mod ships none of them; it requires the game's addons. A map with only small
lines needs nothing of the tower.
