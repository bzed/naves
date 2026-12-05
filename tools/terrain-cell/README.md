<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Terrain cell measurement

A developer tool: starts a DayZ server on a built map with a few lines prepended to the server copy of the
mission's `init.c` that print the game's terrain height (`SurfaceY`) inside cells and the driven surface
(`SurfaceRoadY3D`) along road pieces. `analyse.py` compares them with the possible cell rules. The results and the
commands are in `docs/formats/terrain-cell.md`. `make check` and CI never run it, because it needs the game.
