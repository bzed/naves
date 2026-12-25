<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Eleven buildings in the game

Task 2 of the [buildings plan](../superpowers/plans/2026-12-24-naves-buildings.md): do models of the game stand right on a map that Náves builds?
Checked on 2026-12-25 on a copy of the Berchtesgaden example (1:2, terrain size 2048), with a local server and the headless client.
The buildings were placed by hand in `edits/objects.toml`, on a meadow beside the streets.

Where each door has to be was worked out from the collision mesh before the run, and the camera was put in front of that point.

| Building | Class | Yaw | Ground | Stands right, door where expected | Door open | Ground inside |
|---|---|---|---|---|---|---|
| house 1 | `Land_House_1W01` | 0 | as it is | yes | yes | **yes**, about a third of the bedroom floor; grass too |
| house 2 | `Land_House_1W12` | 30 | as it is | yes | yes | no |
| apartment house | `Land_House_2W03` | 90 | levelled | yes | yes | no |
| church | `Land_Church4_White` | 30 | levelled | yes | yes | no, but blades of grass |
| barn | `Land_Barn_Brick2` | 270 | as it is | yes | yes | no, but blades of grass |
| garage | `Land_Garage_Row_Small` | 180 | levelled | yes | yes | no |
| police station | `Land_Village_PoliceStation_Enoch` | 90 | as it is | yes | yes | no photo |
| shop | `Land_Village_Store_Enoch` | 270 | levelled | yes | yes | no |
| hut | `Land_Camp_House_brown` | 180 | as it is | yes | yes | no |
| school | `Land_City_School` | 0 | levelled | yes | yes | no |
| house on a slope of 10 % | `Land_House_2W02` | 325 | as it is | yes | yes | no |

"Ground inside" covers the room behind the main door, and in house 1 and the barn also the spots where the numbers predicted ground. Other rooms were not photographed.
The player's own action opened and closed the door of nine buildings; the barn door was opened but its closing is unclear, and at the police station only a server script opened it.

## Verdicts

- **Rotation and position: yes.** Also for models whose centre is far off the author's zero (church: 3.4 m to the side, 13.7 m up).
- **Doors: yes.** They are there and open.
- **Foundations: yes.** On levelled ground, on the uneven meadow and on the slope nothing hangs free, and no edge of a levelled place is seen.
- **Low floors: no, they need a levelled place.** The floor of house 1 is 8 cm above the model's zero, and the ground under it varies from -19 to +12 cm.
  The calculation had put 2.1 m² of ground up to 2.8 cm above the floor in this room, and the photo shows it there. The rule of 6.8 (ground at least
  2 cm below the lowest floor) covers this.
- **Tall grass comes through low floors**, also on levelled ground (church). All eleven stood on `en_flowers1`, the tall meadow. Of the 297 Livonia
  sites of the same ten classes 244 stand on `en_grass1` or `en_grass2` and only 2 on `en_flowers1`. So the ground under a building must be one without tall grass.
- The maintainer looked at the photos: the buildings look right.

Not tested, on the maintainer's word: loot (needs economy files, a later task) and infected and the navigation mesh.

## For later

- **Player spawn:** the server rejects the `cfgplayerspawnpoints.xml` that Náves writes ("There are no valid groups", players spawn at 0, 0, 0). Tests with the
  server: the file needs at least two `<group>` entries; ours with a second one is accepted.
- **Saving:** the server says "Landscape does not support Unique IDs, turning off saving and loading of buildings", and the same for doors. Livonia does not
  say it. The cause is not known; duplicate object ids are not it.
- Two of three starts of the client ended by themselves without a crash file. The cause is not known.
- `mapgroupcluster*.xml` of Livonia are copied unchanged into every mission: 225 015 fallen trees, stumps and the like, 113 791 of them on this 8 km map
  and mostly under the ground. This belongs to the loot task, as does Livonia's `areaflags.map`.
- No building on Livonia or Chernarus stands wall to wall with another, so there is no proof of a real row of houses yet.
