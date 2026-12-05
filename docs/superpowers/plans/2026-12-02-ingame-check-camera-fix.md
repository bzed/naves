<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# In-game check: fix the camera after the 2026-11-30 client update (plan for later)

**Goal:** `tools/ingame-check` takes usable shots again with the current client, so that the open in-game check
of editing phase 4 (Task 7: scaled bridge replacements and placed road parts, `BRIDGE_SCALE` `0.5..=2.0`) can be
done. The camera is still the right tool; what changed is not known yet. Find that out first, then fix the helper.

## What is known (from the phase 4 Task 7 runs, `/var/tmp/naves-edit4/game/`)

- Since client 1.30.164423.89 (exe of 2026-11-30; the last good one was 1.30.164289.70) the shots of the
  `staticcamera` in `NavesCam.c` show only far terrain. Everything within roughly 100 m of the camera is missing:
  near ground, roads, houses, placed pieces. Eye shots are sky only; top shots show smeared ground 100-200 m out.
- A control site that rendered fine on 2026-11-27 (5638, 5412, yaw 78) fails the same way. So the cause is not
  the map or the edits.
- The camera is exactly where it was asked to be (`probes/*.txt`, commit 3de5867). The client has the objects:
  `GetObjectsAtPosition` around the camera lists the placed pieces at their built positions and heights.
- The tool code, the start script, the sway config, the mod layout and the world data were the same as in the
  good runs.

## Suspects, cheapest first

1. **The near plane.** The symptom is that everything closer than a fixed distance is missing, terrain
   included. That is what a near clip plane far from the camera looks like, not what object streaming looks
   like. `NavesCam.c` never sets the near plane. `Camera.SetNearPlane(float)` and `GetNearPlane()` exist in
   `3_Game/Entities/Camera.c`, and the player cameras set 0.04-0.07. The update may have changed what a new
   `staticcamera` gets by default.
2. **The spectator position or the network bubble.** The vanilla spectator calls
   `GetGame().UpdateSpectatorPosition(pos)` (`4_World/Entities/DayZSpectator.c`). The server already teleports
   the player to the site, so this would not explain missing terrain. Try it only if 1 does not help.
3. **The view or object distance at start-up.** The client's own settings must not be changed (see the memory
   rule and AGENTS.md); only check that they did not change with the update.

## Tasks

- [x] **1. Probe, do not guess.** In `NcProbe()`, also write `GetNearPlane()` of the camera and the
  current FOV. One short run at the control site only (one game, memory caps, its own headless sway, as in
  AGENTS.md "Testing a built map in the game"). The run answers whether the near plane is wrong.
- [x] **2. Fix.** If the near plane is the cause: call `m_NcCam.SetNearPlane(0.1)` after `SetFOV` and repeat
  the control site. If it is not: try `UpdateSpectatorPosition`. If that fails too, take the shot from the
  player's own first-person view (the server already puts the player at the site; turn them to the yaw and pitch,
  hide the HUD and the hands). That tells a camera problem from a near-LOD problem of the world.
- [x] **3. Control run.** The same client against vanilla Livonia, with the camera at a fixed place. A good
  vanilla shot with the fix proves the tool; compare with `/var/tmp/naves-lots/game2/final`.
- [x] **4. The tool.** `tools/ingame-check/README.md` and `CHANGELOG.md` (tools line) say what changed; the
  Python tests (`python3 -m unittest discover -s tools/ingame-check -p 'test_*.py'`) cover any new probe field.
  Commit as `fix:`.
- [x] **5. Phase 4 Task 7.** Rerun the phase 4 game check with the site list
  `/var/tmp/naves-edit4/game/sites-run3.json` against a build with `objects.toml` (bridge scales 1.78 and 0.6,
  three `asf3_6` and one `panel_concrete_1`). If the shots pass, the range `0.5..=2.0` stands. If a scale fails,
  narrow `BRIDGE_SCALE` in `crates/naves-core/src/edits/objects.rs` with a test, the manual and a changelog line
  (`fix:` commit).

## Outcome (2026-12-05)

Done on branch `ingame-camera-fix`; run data in `/var/tmp/naves-camfix/`.

- Task 1: the probe now writes the near plane and the FOV. The near plane is 0.07 m, as for the player cameras:
  not the cause.
- Task 2: none of the suspects was the cause. `UpdateSpectatorPosition`, aiming with `LookAt` instead of
  `SetOrientation`, and a pitch sweep gave the same pictures. Switching the camera off does not bring the player's
  view back in this client, so the first-person fallback was dropped. The pitch sweep showed that the near world
  is drawn: grass at -90 and -60 degrees. The real cause is the window. Since the update the client draws it at
  the size in the player's `DayZ.cfg` (3840x2160) whatever the headless output is, and the 1280x720 crop
  showed its top-left corner. `run.sh` now makes the output that size (read from `DayZ.cfg`, never written),
  and `drive.py` grabs it whole and scales the shots to 1280 px.
- Task 3: the control site at 3840x2160 matches `/var/tmp/naves-lots/game2/final` (site 1 there).
- Task 4: commit `fix: the in-game check shoots the whole game window`, with README, changelog and tests.
- Task 5: `/var/tmp/naves-camfix/task7/`. Both scaled bridges (1.78 over 35 m and 0.6 over 10.9 m) are drawn
  complete and meet the road at both ends. At 0.6 the deck is 4.6 m wide, narrower than the road. The three
  `asf3_6` pieces and the `panel_concrete_1` stand where they were placed. `BRIDGE_SCALE` `0.5..=2.0` stands.
