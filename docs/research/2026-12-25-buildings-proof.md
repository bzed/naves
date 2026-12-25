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
| house 1 | `Land_House_1W01` | 0 | as it is | yes | yes | no |
| house 2 | `Land_House_1W12` | 30 | as it is | yes | yes | no |
| apartment house | `Land_House_2W03` | 90 | levelled | yes | yes | no |
| church | `Land_Church4_White` | 30 | levelled | yes | yes | no |
| barn | `Land_Barn_Brick2` | 270 | as it is | yes | yes | no |
| garage | `Land_Garage_Row_Small` | 180 | levelled | yes | yes | no |
| police station | `Land_Village_PoliceStation_Enoch` | 90 | as it is | yes | yes | no photo |
| shop | `Land_Village_Store_Enoch` | 270 | levelled | yes | yes | no |
| hut | `Land_Camp_House_brown` | 180 | as it is | yes | yes | no |
| school | `Land_City_School` | 0 | levelled | yes | yes | no |
| house on a slope of 10 % | `Land_House_2W02` | 325 | as it is | yes | yes | no |

"Ground inside" is what one photo per building shows, not every room.

## Verdicts

- **Rotation and position: yes.** Also for models whose centre is far off the author's zero (church: 3.4 m to the side, 13.7 m up).
- **Doors: yes.** They are there and open.
- **Ground: yes.** On levelled ground, on a meadow that varies by 12 cm and on the slope no foundation hangs free. By calculation up to 3 cm of
  ground reach over the low floors of house 1 and the barn (8 cm above the zero); the photos show none.
- The maintainer looked at the photos: the buildings look right.

Not tested, on the maintainer's word: loot (needs economy files, a later task) and infected and the navigation mesh.

## For later

- `mapgroupcluster*.xml` of Livonia are copied unchanged into every mission: 225 015 fallen trees, stumps and the like, 113 791 of them on this 8 km map
  and mostly under the ground. This belongs to the loot task, as does Livonia's `areaflags.map`.
- No building on Livonia or Chernarus stands wall to wall with another, so there is no proof of a real row of houses yet.
