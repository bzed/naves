<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: power lines

Status: design, 2026-12-22, approved by the maintainer. Plan: `docs/superpowers/plans/2026-12-22-power-lines.md`.
Implemented and switched off (`POWER_ENABLED`).

## 1. Intent

OpenStreetMap knows the power lines of a place, often down to the single pole. Náves copies them (`Kind::Power`) but
builds nothing from them; only the vegetation stage keeps trees off them. This design puts poles and wires on the map,
standing on the terrain as built, clear of the roads as built, with a strip through the forest that reads as a power line.

## 2. Goals, non-goals, anti-goals

- Goal: every `power=minor_line` and `power=line` on the map has poles and wires that look like those of the official maps.
- Goal: no pole on a road, track, bridge, lot, building or in water; no wire a vehicle can hit.
- Goal: poles stand where OpenStreetMap has them, unless something built is in the way.
- Non-goal: substations, transformers, pylons of cable cars, street lamps, `power=cable`, power plants. They come with their own work.
- Non-goal: a working power grid, or lines guessed where OpenStreetMap has none (house connections).
- Non-goal: forest density. How dense a wood is belongs to `2026-12-22-measured-forest-density-design.md` (5.9 here).
- Anti-goal: roads, rails or water moving for a pole.

## 3. What was measured (2026-12-22)

### 3.1 How the official maps do it

Read from the object lists of Livonia and Chernarus and from the headers of the models in the user's install.

| | Livonia | Chernarus |
|---|---|---|
| poles, towers and pole transformers | 4427 | 8307 |
| wire pieces of `Power_Wire_50`, `_50_Main` and `Power_WireTel_50_Main` | 8329 | 20 786 |
| span of a wire: 5 % / median / 95 % / 99 % | 29 / 50 / 71 / 92 m | 28 / 46 / 64 / 78 m |
| slope of a wire: median / 95 % / 99 % | 2.6 / 9.8 / 14.8° | 1.0 / 9.1 / 15.1° |
| wire above a road piece under it: 1 % / 5 % / median | 6.0 / 7.2 / 8.5 m | 5.6 / 7.1 / 8.0 m |

(Measured from the centre of the wire model; its lowest point hangs about 0.4 m lower.)

- **A wire is one conductor of 50 m along the model's z axis.** Each span has one piece per conductor, turned and tilted
  from one pole to the next and **scaled evenly to the span**: scales from 0.23 to 2.52, that is spans of 12 to 126 m.
- **Of three conductors one is `Power_Wire_50_Main`, two are `Power_Wire_50`.** Only `_Main` has the map property
  `power lines`, so it probably draws the line on the in-game map.
- **Poles stand upright and keep their size** (scale 1), with few exceptions.
- The common three-wire pole is `Power_Pole_Wood5` (Livonia) and `Power_Pole_Wood5_rus` (Chernarus): 9.2 m tall, the wires side by
  side at x = -1.4, 0 and 1.4 m, 9.2 m above the foot of the model. `Power_Pole_Wood4_A` is 10.9 m tall, wires at 10.8 m.
  Lines end at `Power_Pole_Wood5_End`; three lines meet at `Power_Pole_Wood5_J`.
- The models name no attachment points. The positions above come from where the official wires end. They are the same to
  about 1 cm on hundreds of poles; the ends of a wire lie 0.41 m above the centre of its model (times the scale).
- `Power_Pole_Wood5_J` carries the through line on its **lower** arm, along the model's x axis, 7.4 m above the foot, and the branch
  on the upper arm, along z.
- Poles beside flat roads stand with the foot of the model at the ground (0 to 0.06 m sunk): there is no sinking to copy.
- High voltage uses `Power_HV_Tower` (18.6 m) with the 100 m piece `Power_HV_Line`, and `Power_VHV_Tower` (43.6 m) with pieces of
  about 250 m, mostly at spans of 239 to 243 m. These line pieces are never scaled or tilted, although the towers of a span
  differ by 6 m (HV) and 13 m (VHV) in height at the median. **How they meet the towers on a slope is not understood.** The
  game may bend them along the ground.
- **The forest stands close to small lines.** Trees per metre of distance from a wire, against the level at 30 to 40 m: on
  Livonia about half at 0 to 4 m, about 80 % at 8 to 10 m. At the HV towers of Chernarus: 23 % within 5 m, 82 % at 10 to 15 m.

All models named above are in the base game's archives `structures_industrial.pbo` and `structures_industrial_bliss.pbo`. The
Nasdara archive has more, which stay unused because of the open question of players without that DLC.

### 3.2 The Berchtesgaden example (scale 1:2)

42 `minor_line` ways touch the area, about 5.8 km on the map; no `power=line` lies on it. 334 of 350 way nodes are tagged as
a pole or tower. Spans on the map: median 34 m, 95 % under 91 m, so most real poles can be used as they are. Four way ends join
other ways, two of them three or more. Few ways carry more tags than `power` (`cables` on 9 of 42).

### 3.3 What happened at site 33

The vegetation check (build of 2026-12-19) saw "no strip, dense trees" there. Measured now on the object list of that build:

- **The photo was in the right place**: 0.3 m from the line, looking along it.
- **The rule worked**: of 275 315 trees 2 stand closer than 4 m to a line (not looked into), and the next ones begin at 4 m.
- **The strip was there but could not be seen**, for three reasons:
  1. The 4 m count to the trunk. The trees near the lines have crowns of 4.2 m radius at the median and 6.8 m at the 95th
     percentile, so they close over a strip of 8 m. At site 33, 20 % of the line lies under a crown, on all lines 6 %.
  2. Bushes fill the strip about three times as densely as the ground beside it (70 against 25 per hectare).
  3. Nothing stands there. Without a pole or a wire a strip is just a gap. The site lies in the middle of a span of 297 m, for
     which OpenStreetMap has no poles.

So it is not a defect of the mask. 5.7 changes the strip, and the poles and wires do the rest.

## 4. Approaches

1. **One wire per conductor, scaled to the span, poles at their OpenStreetMap places.** What the official maps do. Any span
   and slope works. Needs a small table of attachment points. **Recommended.**
2. **Poles at a fixed 50 m, wires unscaled.** No scaling, but the poles leave their real places, and every bend and end needs a
   span of another length anyway.
3. **Poles without wires.** Little work, but the maps of the game have wires, and their absence would show at every pole.

## 5. The design

### 5.1 Stage and order

A new stage runs after the roads, rails, water, lots and their earthwork, on the final terrain, and before the vegetation. It
reads the `Surroundings` to find free places, and adds its lines **as built** to them in place of the OpenStreetMap lines. The
strip through the forest then follows the poles that are really there. The stage changes no terrain. It is switched off by a constant
(`POWER_ENABLED`), like the other stages, until the maintainer has seen it in the game. While it is off, the build is byte for
byte the one of today, including the strips.

### 5.2 Which line gets what

| OpenStreetMap | Poles | Conductors |
|---|---|---|
| `minor_line` | `Power_Pole_Wood5`, at an end `_End`, where a third line joins `_J` | 3 |
| `minor_line` that needs more height (5.5) | `Power_Pole_Wood4_A` | 3 |
| `line`, any voltage | `Power_HV_Tower` | 6 on the arms and the earth wire at the tip |

- One wire of each span is `_Main`, for the in-game map.
- All wires are `Power_Wire_50`/`_Main`, also at the towers: the game's own HV pieces are not understood on slopes (3.1).
  The test in the game (2026-12-23) showed that single wires meet the insulators and follow slopes, and that `Power_HV_Line` misses the
  towers on a slope and fits only 100 m spans; it is not used. The maintainer then decided to build `power=line` with smooth wires, 1.5 % sag
  and the earth wire.
- **The tower runs along its model's x axis** and its arms lie along z, a quarter turn off the wooden poles. A wire ends at the end of an insulator,
  not at the arm, so the points of the incoming and the outgoing side differ (x -0.70 and +0.73 m).
- **Joints.** `_J` takes three ends of `minor_line`. With four or more, the straightest pair runs through a normal pole and every other line
  ends on an `_End` pole of its own beside it. Where a `minor_line` meets a `power=line`, it ends on an `_End` pole beside the tower.
  Such ends are not wired to each other. Where three or more ends of `power=line` meet, the straightest pair runs through the tower and every other
  one ends on a tower of its own, 12 m along its line, or further where it leaves the joint at a small angle: the distance is
  `room / sin(a)`, at least 12 m and at most 60 m, with `a` the smallest angle below 90 degrees to another line end at the joint and
  `room` the arm reach of the tower, its outermost conductor and 1 m (about 6.3 m, so 18 m at 20 degrees). Below about 6 degrees
  the 60 m are not enough, and the checks of the wires decide. The angle and the distance are those towards the site of the line
  that the tower heads for: the first one far enough from the joint for that distance. The sites before it are dropped; a line
  with no such site is too short and is not built. The towers of one joint settle this in three rounds.
- `Power_VHV_Tower` is not used at first. Its spans of 240 m do not fit a map at 1:2, where a real span of 350 m is 175 m.
- The attachment points are our own measurements and live in a table in the code, like the panel height of the bridges. The
  build reads the size of the installed model and stops with an error that names the model if it no longer fits the table.

### 5.3 Where the poles stand

1. The ways are cut at the map edge and joined at shared nodes. Every tagged pole or tower, every end, every joint and
   every bend of more than 5° gets a pole.
   A bend is the turn since the last pole, so a gradual curve gets poles too.
2. **Long spans depend on the line** (maintainer, 2026-12-22: 300 m is normal for a high-voltage overland line, and too far for the
   supply of a remote house):
   - `minor_line`: divided evenly so that no span is longer than 90 m (99 % of Livonia's are under 92 m). Site 33's 297 m becomes
     four spans of 74 m, also across a valley.
   - `line`: the towers of OpenStreetMap are kept and none is added to shorten a span. Only a height that cannot be reached
     otherwise adds one (5.5).
3. **Crowded poles are thinned**: an untouched straight pole goes if both its spans are under 20 m.
4. **A pole keeps clear of what is built**: 1 m plus its own half width from roads, paths, lots, decks, buildings and models the
   user placed, 3 m from a rail bed, and it stands out of water. A pole that is in the way is moved, by the first that works:
   - with the road, where the line runs along a road that was moved (the rule for roadside trees, `Followers`), so that a line beside
     a road stays on its side;
   - along the line, up to a third of the span;
   - sideways, up to 4 m;
   - it is dropped, if the joined span is at most 90 m (`line`: 300 m).

   A move keeps both spans at 90 m where there is room. Where neither that nor dropping the pole within 90 m helps, a
   move may make spans of up to 126 m, and after that a dropped pole may leave a joined span of up to 126 m.

   If nothing works, the line ends there with end poles on both sides, and the build reports it.
5. A pole stands upright. Its foot goes to the lowest terrain height under its base, so that no edge floats on a slope.
6. In a bend a pole faces the middle of the two directions. A joint pole takes the straighter pair of its
   lines on its lower arm and faces the third with the upper one.

### 5.4 The wires

A wire runs from attachment point to attachment point, turned, tilted and evenly scaled as in 3.1. The conductors of a span
keep their order from pole to pole and never cross: where the next pole faces the other way, the points are swapped. The sag comes with the
model, 0.8 m at 50 m and about 1.5 m at 90 m.

A wire grows thicker with its scale, and the official maps stop at 126 m. A conductor of a `line` is therefore a **chain of equal pieces**
of at most 100 m (one piece up to 100 m), hung on one curve with a sag of **1.5 % of the span** (4.5 m at 300 m; maintainer, 2026-12-23). With 2.5 %
the lowest conductor would hang under 5 m on flat ground at 300 m, as the towers of the game are only 18.6 m tall.

The model of the wire sags by itself, by 1.64 % of its length. Scaled evenly, each piece would hang lower than the curve asks and the chain would
have a kink of almost 4° at every joint. So a piece of a `line` gets **a height scale of its own**: the sag the curve has over this piece, divided by
the 0.82 m of the model. A curve cut into n equal pieces sags 1/n² of its whole sag in each. The pieces then meet without a kink. The width
grows with the length, as before. The wires of a `minor_line` stay evenly scaled. The heights of 5.5 are checked on the curve.

### 5.5 Crossing roads, rails and water

Roads, rails and water are never moved, and a crossing needs no pole of its own. The lowest point of the wire, **sag
subtracted**, is checked along the whole span:

| Under the wire | Least height |
|---|---|
| road, track, bridge deck, lot | 6 m above the surface as built |
| rail | 7 m |
| ground, path, water | 5 m |
| another power line | 1 m between the wires, the higher voltage on top |

Where the height is missing, in this order: move one of the two poles along the line (up to a third of the span) to the higher
ground; add a pole; use the taller pole on both sides. If that is not enough, the span gets no wires and the build reports the
place. A missing wire is better than one that stops a truck. A `Power_Pole_Wood5` line on flat ground hangs at 7.7 m
or more (6.7 m beside a joint pole, whose arm is lower), so this concerns embankments, bridges and crests.

### 5.6 Crossing buildings

Náves places no houses yet. Lines run over OpenStreetMap buildings as they do in reality, only poles avoid them. The generator of the
buildings checks its roofs against the wires when it comes.

The same goes for models the user placed: poles avoid them, and a wire that passes over the outline of one is reported, not changed.

### 5.7 Crossing forest

- **No crown over the line.** A tree is kept off by its own crown radius plus 2.5 m from the centre line (1.5 m to the outer
  wire, 1 m of air), and at least by the 4 m of today. A small tree may stand at 4 m, a wide beech at 9 m. This is a keep-free distance like the others: it
  removes trees and adds or thins none elsewhere.
- **`power=line` keeps its 15 m**: the outer arm of the tower (2.8 m) and a crown of 6.8 m fit in it.
- **Where a line is not built** (an interruption or a span without wires) the strip of the
  OpenStreetMap line stays as it is today, scrub included. A real clearing is there in any case.
- **Bushes stay** in the strip, as decided for the vegetation, but none within 1 m of a pole.
- On the measured build this touches 143 of 275 315 trees, about 0.05 %.

### 5.8 Objects, editing and report

- Poles are ordinary objects with ids from OpenStreetMap (way and node, or way and position for added ones), so a change elsewhere does
  not rename them. The user can move, turn, replace and delete them like other objects.
- **Wires are made after the user's edits**, from the poles as they stand then. A moved pole takes its wires along, a deleted one lets
  its neighbours connect; on a `minor_line` only if the span stays under 126 m, the longest the official maps have, on a `line` at any length. Wires cannot be edited themselves.
- **One pass, no loop:** place the poles, fix them (5.3, 5.5), apply the edits, make the wires. An edit never shifts another
  pole. If a wire hangs too low **because of an edit**, it is built all the same and reported: the user sees it and decides.
- **Edits survive a change of the model.** The build may turn a pole into `_End`, `_J` or the taller one because something nearby
  changed. An edit of a pole therefore matches by its id and not by its model (the overrides of today also compare the model).
  An edit whose pole no longer exists is reported as orphaned, like the others.
- **A pole replaced by a model that is not in the table of 5.2** has no attachment points: it stands without wires, the line is
  interrupted there, and the build says so.
- `report.json` gets a section `power`: length, poles, added, moved and dropped poles, wires, spans without wires. The build gives findings
  for an interrupted line and for a span without wires; only the build gives them (there is no `naves validate` command yet).
  Wires of spans that pass through the box of a `Power_HV_Tower` they do not end at (the model's half box, turned with the
  tower, from foot to tip, tested against the sagging curve) give one finding per tower (`power_wire_through_tower`) that names the
  tower's line and the others. The wires stay and nothing is placed differently. Wooden poles are not checked.
- The models are unpacked for binarize from the user's install, as the road and plant models are. The mod ships none.

### 5.9 Together with the forest density plan

The two plans do not depend on each other and can be built in either order. The density plan decides how closely trees stand
and lists the keep-free distances as "used" at a measured place (its 5.4); this plan changes one of those distances. No fill density,
spacing or closeness changes here, and the strip never becomes an input of the density.

## 6. Constraints

`AGENTS.md` holds: test first, no game data in the repository, no panics on file contents, reproducible output, documentation and
`CHANGELOG.md` in the same commits. The stage adds at most 5 s to the example's build. It starts after the railways and water
are merged, because poles must avoid both and rails need their clearance.

## 7. Testing

- Placement on synthetic maps: poles at their nodes; a 297 m span of a `minor_line` gets four parts; a pole on a road moves along the line, then sideways,
  then drops; a line beside a moved road stays on its side; an end, a bend, a joint of three; a line across the map edge.
- A `line` with a span of 300 m gets no added tower, and its chain has no gaps and no piece over 100 m.
- Wires: both ends within 0.05 m of the attachment points on flat ground, on a slope of 15° and at scales 0.5 and 1.8; no crossed conductors;
  one `_Main` per span.
- Heights: a road on an embankment and a crest under a span each get a fix from 5.5; a hopeless one gets no wires and a finding.
- Forest: no crown over the outer wires; the trees farther than their crown radius plus 2.5 m from any line are the same, byte
  for byte, with and without the crown rule; bushes remain.
- Edits: a moved pole moves its wires; a deleted pole joins its neighbours; ids survive an unrelated road edit; a moved pole stays moved when its
  model changes to `_End`; an unknown model interrupts the line.
- Switched off: the build is byte for byte as before.
- In the game (`tools/ingame-check`): **site 33 again** from the same spot, a road crossing with a truck under it, a steep span,
  a joint, a line end, and the in-game map. For `power=line` a small map elsewhere, because the example has none.

## 8. Left to the builder

Names of modules and types, how the search in 5.3 and 5.5 samples the line, how the object type carries tilt and absolute height (today
`GeneratedObject` has yaw and scale only), how the mask learns a tree's crown radius, and the split into commits.

## 9. Designer's calls to check

These are my proposals, not decisions of the maintainer:

1. Wooden poles everywhere for `minor_line`. The game also has concrete ones (`Power_Pole_Conc3`), but `material` is tagged too
   rarely to choose by it (2 poles in the example).
2. `power=line` gets the 18.6 m tower whatever its voltage, and the 43.6 m tower is left out at first.
3. The clearances of 6, 7 and 5 m. The official maps go down to about 6 m over roads, before the sag.
4. A span without wires where nothing else helps, instead of a wire that hangs too low.
5. The crown rule for the strip (5.7), instead of a fixed wider strip.
6. High-voltage spans of more than 100 m as a chain of wire pieces with 1.5 % sag (5.4). The official maps have no example of it.
7. Poles are not scaled at 1:2, like bridges and houses.
8. A wire that is too low because of a user's edit is built and reported, not left out (5.8).
9. The strip stays where a line is not built (5.7).
10. A joint of four or more, or of a small and a large line, is shown as line ends beside each other (5.2).
