<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Farms and single houses in the game

Pictures of 2026-12-28, Berchtesgaden example at 1:2 and 2048, built from `fe73a8a2` with buildings switched on by hand and
small streets off: 1699 of the 2097 buildings of farms, hamlets and single houses stand. `tools/ingame-check` took an
eye-level and an overhead shot at 16 sites, 32 pictures, in one run without a crash. They were judged from outside:
nobody walked through the doors, and the rooms were not looked at.

| site | what | judged |
|---|---|---|
| 1, 2 | farms on flat ground | right; yard, houses and barn stand level, doors at the ground |
| 3 | barn on a slope | not judged: trees hide it from this side |
| 4 | long barn, 1.4 m of fall | right |
| 5 | mountain huts | right; one stands close to the edge of a cliff, on firm ground |
| 6, 7 | single house on a steep slope, door side and low side | right; the ground below it is a visible mound |
| 8 | the most uneven one, 3.2 m from the zero to the lowest ground | right; stands on its bank above the road |
| 9 | shop on a slope | right |
| 10 | large metal barn | right |
| 11, 13 | chapels | right |
| 12 | church | the church is right, but a house stands a few metres in front of its door |
| 14 | house moved by 60 m | stands right, on a rock in the forest, without a way to it |
| 15 | St. Bartholomä, moved 18 m across a path | right; at the shore, where one expects it |
| 16 | hotel, moved 36 m across a road | right |

No building floats, sinks in or leans, and none stands on a road.

To do: keep more ground free in front of the main door of a landmark. Today every entrance keeps 2 m, which lets a house
stand right before a church.
