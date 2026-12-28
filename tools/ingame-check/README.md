<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# In-game road check

A developer tool: it photographs a fixed list of road sites of a built map in the game, so that every stage
of a road change can be judged by looking at the same places before and after. `make check` and CI never run
it, because it needs the game.

1. Make the site list from a built project (reads `build/report.json` and places the roads again; needs the
   project's data and the DayZ tools like `road-analysis`):

   ```sh
   cargo run --release -p naves-export --example road-sites examples/berchtesgaden /var/tmp/roadlook/sites.json
   ```

   Sites are picked from the build's own data (`naves_export::sites`): straight pieces that meet at a slight
   angle (interior angle 150 to 180 degrees), the tightest arcs and hairpins, a junction, a dead end, a bridge
   of each material, a bridge over a dip (a bridge that OpenStreetMap does not have), the
   highest embankment, the deepest cutting and the steepest side slope (rock face) from the height profiles
   against the original ground, the steepest painted path and a long gentle one, the two worst findings of each
   road rule, the two largest changes of the clean-up's island step (category `island`, the largest move of a
   junction) and carriageway step (category `carriageway`, the run in metres) and square-join step (category `squared-join`, the distance a node moved), and fixed sites of the Berchtesgaden example (the roundabout, Hammerstielstrasse, the two
   bridges over a road, and at terrain size 2048 the ten named sites of the road simplification: A, B,
   Bahnhofstrasse, the station, the St 2097 lens, the B 305 pair, the kept roundabout and the three loops of issue #63). Keep `sites.json`; a later run with the same file photographs the
   same places.

2. Run the game check on the project's `build/` folder:

   ```sh
   tools/ingame-check/run.sh examples/berchtesgaden/build /var/tmp/roadlook/sites.json /var/tmp/roadlook/before
   tools/ingame-check/run.sh examples/berchtesgaden/build /var/tmp/roadlook/sites.json /var/tmp/roadlook/test 1 2 3  # only sites 1 to 3
   ```

   The out folder gets `shots/`, `index.md`, `sheet1.png` ... (six sites per contact sheet), `probes/`,
   `sites.json`, the server tree with its logs, and `settings.diff`.

## What it does

- Builds the helper mod `NavesCam/` (a static camera for the client and a player teleport for the server, driven
  by small files in `$profile:`) and signs it with a key made at run time (`dayzmake keygen`).
- Makes its own server tree under the out folder with free ports, `verifySignatures = 2`, `BattlEye = 0`, the
  build's mission with noon and clear weather patched into the tree's copy of `init.c`.
- Starts the client only inside a headless sway (`dayz-client-headless.sh` of the `dayz-dev` skill; set
  `DAYZ_DEV_SCRIPTS` if the skill is somewhere else), with `-mod=@naves_<world>;@NavesCam` and no `-name=` and no
  `-profiles=`. The mod folders are symlinked into the DayZ install for the run.
- Stops only its own client when it ends: the `DayZ_x64.exe` whose `WAYLAND_DISPLAY` is the run's headless sway.
  A game the player starts during the run is never touched (no kill by process name).
- Since the client update of 2026-11-30 the client draws its window at the size in the player's
  `Documents/DayZ/DayZ.cfg` (`WindowWidth`, `WindowHeight`), whatever the headless output is. The run reads that
  size and never changes the file, makes the headless output that size (`RES` for
  `dayz-client-headless.sh`) and reports it with one line, and scales the shots to 1280 px wide. Without a usable
  pair of values in the file it uses 1280x720. A `RES` you set yourself is kept as it is.
- Makes no sound output of its own and by default starts the client without sound: `NAVES_GAME_AUDIO=off` (the
  default) adds `winepulse.drv,winealsa.drv=d` to `WINEDLLOVERRIDES` for the client's process only (an existing
  value is kept and extended; nothing is written to the Wine prefix). `NAVES_GAME_AUDIO=on` brings back the old
  way: the game plays into the sink named in `NAVES_GAME_SINK` (`PULSE_SINK` is set to it for the client), or into
  the default output when the variable is not set. Before a start it destroys the sinks named
  `naves-ingame-check-<pid>` whose process is gone (left by older versions of this script that were killed) and
  nothing else. It never restarts `wireplumber` or `pipewire` and never makes a sink.
- Pins sway and the game to one GPU (`client_env.sh`): `WLR_RENDER_DRM_DEVICE=/dev/dri/by-path/pci-<addr>-render`
  for sway and `MESA_VK_DEVICE_SELECT=<vendor>:<device>` (read from sysfs) for the game's Vulkan. `NAVES_GAME_GPU`
  gives the PCI address (`0000:03:00.0`). Without it the script takes, among the cards with a render node, the one
  with the most video memory (a discrete card has its own, the CPU's integrated GPU only a small carve-out), then
  the one with `boot_vga` 1, then the lowest card number. It stops with a message when the address has no render
  node.
- Adds one line to `starts.tsv` in the out folder for every start of the client: UTC time the client was started, audio
  mode, GPU, outcome (`connected`; `kicked` by the server; `crashed`, when the client died before it connected or
  after it connected and the run failed, with the last lines of the client's `game.log` and the newest
  `crash_*.log` or RPT of the client profile newer than the start; `failed_to_start`, e.g. sway refusing the render
  device; `timeout`), so that crash rates of runs can be compared.
- Waits 240 s for the first acknowledgement of a run and 40 s for the later ones. A map whose world class is
  `Sakhal` or `Nasdara` takes much longer to start than Livonia's (the client was still loading sound sets after
  40 s), so `NAVES_ACK_TIMEOUT` sets the first one (whole seconds, 240 when unset).
- Takes an eye-level and an overhead shot at each site with `grim`, and keeps what the client itself reports
  about each camera move in `probes/`: the position the camera ended up at against the asked one (the run says
  so when they differ by more than half a metre), the objects the client finds around it, and the camera's
  `view` line with its near plane and the FOV, which the run prints for every shot. A shot of nothing can then
  be told from a camera that missed, or from a near plane that clips the world away.
- Give a site a `"pitch_deg"` (`"pitch_deg": -12.5`) in `sites.json` to shoot its eye-level shot at that
  pitch instead of the fixed 2 degrees down, for a site that needs another view (onto a deck, under a bridge).
- The client's probe carries a `player x y z` line with the position it sees the player at; the run prints how
  far the player is from the camera for every shot.

## Mods

A build of a project with `[[mods]]` has `build/mods.json`, the mods players need. The run finds them as Náves does
(Workshop items by their id in the Steam libraries, other mods by their folder name below `[models] mods_path` of
Náves' `settings.toml`) and loads them before the map, in the order of the file, on the server and the client. A mod
that is not there stops the run before anything is started. In the DayZ install and the server tree they are links
named `@naves_dep_<id>` (`@naves_dep_f<n>` for a mod from the mods folder), and their `.bikey` files are copied into
the tree's `keys/`, named after the mod's link; a mod without one is reported, as the server then kicks the client. Only the mods of the file are
loaded: a mod that they require, but that no model of the map comes from, is not.

## What it protects

- It refuses to start while a DayZ client runs (also `DayZDiag`), with less than 20 GB of free memory, or if it would overwrite
  a file it did not make.
- It copies the player's files in `Documents/DayZ/` to `documents-before/` in the out folder before and compares
  `steamuser_settings.DayZProfile` after: any difference apart from the `lastMP*` lines that the game writes when it
  connects fails the run. It never edits, replaces or deletes those files, apart from the key presets below.
- The key presets (`*.dayz_preset_*.xml`) hold the player's key bindings. The run starts the client without the
  player's mods, and the game then rewrites such a file without the mods' keys. After the run's client has ended,
  every preset that differs from the copy, or is gone, is put back from it, byte for byte and with its time, with one
  line of output (`presets.sh`). The line names where the version it replaces is kept (`documents-replaced.*/` in the
  out folder; no run removes such a folder). The two files are exchanged in one step (`mv --exchange`: coreutils 9.5
  or newer; the run tries it before anything else and stops if it does not work), so a version that the player saves
  in the last moment is noticed and goes back; if that cannot be done, the run names where it is. Presets that did not
  exist before stay.
- A preset is **not** put back when a version of the player's could be lost: a DayZ client that is not the run's was
  seen at any time during the run or runs at its end, the file changed after the run's client ended, the run's client
  was never seen or is still running, the version it would replace cannot be kept, or the watch of the clients did not
  run to the end (also when it could not note what it saw, or had to be killed, because the out folder is full or
  read-only). The run then fails and names the player's version, moved to `documents-kept.*/` in the out folder. No
  run removes such a folder; delete it by hand. A copy that differs from the player's presets when the next run starts
  (e.g. after a killed run) is kept the same way, and if it cannot be renamed, the run stops without touching it.
- After a run that was killed hard, nothing is put back. A later run into **another** out folder takes the rewritten
  preset for the player's: before you run again, copy the preset from the killed run's `documents-before/` back to
  `Documents/DayZ/`. A file `.naves-restore.<preset>.*` there is left from a run that was killed while it put that
  preset back, or that could not keep a version elsewhere. It may be the only copy of something the player saved in
  that moment: compare it with the preset before you remove it. The next run names it and leaves it.
  A folder `.naves-try.*` there is left from a run that was killed while it tried to exchange two files of its own: the
  next run removes it when it holds nothing but those two, and only names it otherwise.
- One run at a time for a profile folder, whatever the out folder, and one for an out folder, whatever the profile: the
  run holds a `flock` on `Documents/DayZ/` and on the out folder.
- Which processes are the run's own client decides what is put back. Its own are those with the display of its
  headless sway or its mark (`NAVES_INGAME_RUN`) in the environment, and their children; a shell that only names the
  program in a command string is not counted; every other one is somebody else's. The run ends with one line that
  lists both.
- Ctrl-C, `TERM`, `HUP` and a closed output pipe are ignored while the run cleans up.
- Its only files in the client's profile folder are `nc_cam.txt`, `nc_ack.txt` and `nc_client.txt`, removed
  at the end.
- A run that was killed hard leaves its `@naves_<world>` and `@NavesCam` symlinks in the install. A new run removes
  those at the start, with a line for each, and only when they are symlinks: a folder or a file at that path stops
  the run instead of being touched.
- The links to other mods are never overwritten or removed when they were there before: a link, folder or file at a
  `@naves_dep_*` name that the run needs stops it, also a link a killed run left (remove it by hand).
- A `trap` stops client, server and sway and removes the symlinks in the install on every exit, also on failure.
