#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Photographs the road sites of a built map in the game: a test server and the headless client, both only
# inside headless sway, a helper mod that moves a static camera, one eye-level and one overhead shot per
# site. Never run by `make check` or CI: it needs the game.
#
#   tools/ingame-check/run.sh <build dir> <sites.json> <out dir> [site id ...]
#
# <build dir> is a project's build/ folder (it holds @naves_<world>/ and missions/dayzOffline.<world>/, and
# mods.json when the project has mods: the mods it names are loaded before the map, see mods.sh);
# sites.json comes from `cargo run --release -p naves-export --example road-sites`; <out dir> must be below
# /var/tmp or /tmp and gets the shots, index.md, contact sheets (sheet1.png ...), the server tree and logs.
# The same sites.json gives the same sites, so a later run is comparable with an earlier one.
#
# What it never does: edit, replace or delete a file of the player's settings (it only compares
# Documents/DayZ/steamuser_settings.DayZProfile before and after and fails on any difference but the
# lastMP* lines the game writes by itself); pass -name= or -profiles= to the client; start a game
# while one is running; use the default ports. Its own files in the client's profile folder (nc_*.txt)
# are removed again, and so is every symlink it made in the DayZ install. Client, server and sway are
# stopped when it ends, also on failure.
#
# Needs: dayzmake 2.0.0 or newer, sway, grim, ImageMagick (montage), python3, a DayZ client (app 221100),
# the DayZ Server (app 223350) and Proton as for dayz-client-headless.sh of the dayz-dev skill.
# Environment: STEAM_ROOT (default ~/.steam/debian-installation), DAYZ_DEV_SCRIPTS (the dayz-dev skill's
# scripts folder, default ~/.claude/skills/dayz-dev/scripts), RES (the headless output's size; defaults to the
# game window's size from the player's DayZ.cfg), SHOT_CROP (grim region, see drive.py), MIN_FREE_GB (free
# memory needed to start, default 20), NAVES_GAME_AUDIO (off, the default: the client's Wine gets no sound
# driver, for this process only; on: the game plays into NAVES_GAME_SINK or the default output), NAVES_GAME_SINK
# (the sound output when NAVES_GAME_AUDIO=on), NAVES_GAME_GPU (the PCI address, e.g. 0000:03:00.0, of the GPU sway
# and the game use; default: the discrete one, see client_env.sh). Every start of the client adds a line to
# <out dir>/starts.tsv (time, audio, GPU, outcome). SHOT_SIZE (the game window's size, see drive.py) is passed on by the
# run itself and not meant to be set.
set -euo pipefail

die() { echo "error: $*" >&2; exit 1; }

[ $# -ge 3 ] || die "usage: $0 <build dir> <sites.json> <out dir> [site id ...]"
BUILD=$(cd "$1" && pwd -P) || die "no build dir $1"
SITES=$(readlink -f "$2")
[ -f "$SITES" ] || die "no sites file $2"
mkdir -p "$3"
OUT=$(cd "$3" && pwd -P)
shift 3
case "$OUT" in /var/tmp/* | /tmp/*) ;; *) die "the out dir must be below /var/tmp or /tmp, not $OUT" ;; esac

HERE=$(cd "$(dirname "$0")" && pwd -P)
# shellcheck source=tools/ingame-check/audio.sh
. "$HERE/audio.sh"
# shellcheck source=tools/ingame-check/client_env.sh
. "$HERE/client_env.sh"
# shellcheck source=tools/ingame-check/mods.sh
. "$HERE/mods.sh"
STEAM_ROOT=${STEAM_ROOT:-$HOME/.steam/debian-installation}
SCRIPTS=${DAYZ_DEV_SCRIPTS:-$HOME/.claude/skills/dayz-dev/scripts}
INSTALL=$STEAM_ROOT/steamapps/common/DayZ
PFX=$STEAM_ROOT/steamapps/compatdata/221100/pfx/drive_c/users/steamuser
DOCS=$PFX/Documents/DayZ
CLIENT_PROFILE=$PFX/AppData/Local/DayZ
SETTINGS=steamuser_settings.DayZProfile

for tool in dayzmake sway grim montage python3 free flock; do
  command -v "$tool" >/dev/null || die "$tool not found"
done
for s in free-ports.sh make-server-tree.sh dayz-client-headless.sh find-dayzserver.sh; do
  [ -x "$SCRIPTS/$s" ] || die "$SCRIPTS/$s not found: install the dayz-dev skill or set DAYZ_DEV_SCRIPTS"
done
[ -f "$DOCS/$SETTINGS" ] || die "no $DOCS/$SETTINGS: has the game been started once?"
[ -d "$CLIENT_PROFILE" ] || die "no client profile folder $CLIENT_PROFILE"

MODS=("$BUILD"/@naves_*)
[ ${#MODS[@]} -eq 1 ] && [ -d "${MODS[0]}" ] || die "$BUILD must hold exactly one @naves_<world> folder"
MOD_NAME=$(basename "${MODS[0]}")
WORLD=${MOD_NAME#@naves_}
MISSION=$BUILD/missions/dayzOffline.$WORLD
[ -f "$MISSION/init.c" ] || die "no mission $MISSION"

# the mods of build/mods.json, found before anything is started or changed
load_mods "$BUILD" "$STEAM_ROOT" || die "the mods of $BUILD/mods.json cannot be loaded"
check_mod_links "$INSTALL" || exit 1

# the game needs memory; one game at a time (the client script refuses a second one itself)
avail=$(free -g | awk '/^Mem:/ {print $7}')
[ "$avail" -ge "${MIN_FREE_GB:-20}" ] || die "only $avail GB of memory available (MIN_FREE_GB=${MIN_FREE_GB:-20})"
"$SCRIPTS/dayz-client-headless.sh" status >/dev/null || die "a DayZ client is already running; one game at a time"
for f in nc_cam.txt nc_cam.txt.tmp nc_ack.txt nc_client.txt; do
  [ ! -e "$CLIENT_PROFILE/$f" ] || die "$CLIENT_PROFILE/$f exists and is not ours; look at it before running"
done

# One run at a time, from any checkout: another run that has not started its client yet already has its links in the
# install, and they would be taken for stale ones below. The server and the client keep the lock as long as they live.
# A DayZDiag (`naves navmesh`) has a link there as well.
exec 9>"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/naves-ingame-check.lock"
flock -n 9 || die "another run of this script is going on; one game at a time"
if pgrep -f '[D]ayZ(Diag)?_x64\.exe' >/dev/null; then die "a DayZ client or DayZDiag is running; one game at a time"; fi

# A run that was killed hard (`kill -9`, a crash, a dead sway) leaves its links in the install. Only a symlink is
# removed — the client-start check below stops on anything else at that path, so a folder or a file is never touched.
# The links to other people's mods (@naves_dep_*) are not removed here: one that is in the way stopped the run above.
for stale in "$INSTALL"/@naves_* "$INSTALL"/@NavesCam; do
  [ -L "$stale" ] || continue
  case ${stale##*/} in @naves_dep_*) continue ;; esac
  rm -f -- "$stale"
  echo "removed the stale link $stale"
done

TREE=$OUT/server
STATE=$OUT/client-state
CAM=$OUT/cam
LINKS=()
LINK_TARGETS=()
SERVER_PID=
START_OUTCOME=
START_TIME=

# --- the player's settings: copy before, compare after -------------------------------------------------
rm -rf "$OUT/documents-before"
mkdir -p "$OUT/documents-before"
for f in "$DOCS"/*; do [ -f "$f" ] && cp -p "$f" "$OUT/documents-before/"; done

check_settings() {
  local changed=0 f
  # the game writes lastMPServer, lastMPServerName and lastMPMission itself when it connects
  if ! diff <(grep -v '^lastMP' "$OUT/documents-before/$SETTINGS") <(grep -v '^lastMP' "$DOCS/$SETTINGS") \
    >"$OUT/settings.diff"; then
    echo "ERROR: the player's settings changed, see $OUT/settings.diff" >&2
    cat "$OUT/settings.diff" >&2
    changed=1
  fi
  for f in "$OUT"/documents-before/*; do
    [ "$(basename "$f")" = "$SETTINGS" ] && continue
    cmp -s "$f" "$DOCS/$(basename "$f")" || echo "note: the game itself rewrote $(basename "$f")" >&2
  done
  return $changed
}

# The DayZ clients started in this run's headless session: those whose environment carries our WAYLAND_DISPLAY.
own_clients() {
  local display pid
  display=$(cat "$STATE/wayland-display" 2>/dev/null) || return 0
  [ -n "$display" ] || return 0
  for pid in $(pgrep -f '[D]ayZ_x64\.exe'); do
    tr '\0' '\n' < "/proc/$pid/environ" 2>/dev/null | grep -qxF "WAYLAND_DISPLAY=$display" && echo "$pid"
  done
  return 0
}

# --- clean up: always ----------------------------------------------------------------------------------
cleanup() {
  local status=$? pid alive
  trap - EXIT INT TERM
  set +e
  # the one line of this start for starts.tsv; a client that connected and is gone before a failed end crashed
  if [ -n "$START_OUTCOME" ]; then
    alive=0
    [ -z "$(own_clients)" ] || alive=1
    START_OUTCOME=$(final_outcome "$START_OUTCOME" "$status" "$alive")
    record_start "$OUT" "$START_OUTCOME" "$STATE/game.log" "$START_TIME" "$CLIENT_PROFILE"
  fi
  "$SCRIPTS/dayz-client-headless.sh" stop "$STATE" 2>/dev/null
  if [ -n "$SERVER_PID" ]; then
    kill -- "-$SERVER_PID" 2>/dev/null || kill "$SERVER_PID" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$SERVER_PID" 2>/dev/null || break; sleep 1; done
    kill -9 -- "-$SERVER_PID" 2>/dev/null || kill -9 "$SERVER_PID" 2>/dev/null
  fi
  # Only the client of this run's own session: the player may be running DayZ at the same time, and a name match
  # (pgrep DayZ_x64.exe) would kill their game too. Ours is the one whose WAYLAND_DISPLAY is our sway's.
  for _ in $(seq 1 30); do [ -z "$(own_clients)" ] && break; sleep 1; done
  for pid in $(own_clients); do echo "warning: the client of this run is still running, killing $pid" >&2; kill -9 "$pid"; done
  unlink_ours
  rm -f "$CLIENT_PROFILE/nc_cam.txt" "$CLIENT_PROFILE/nc_cam.txt.tmp" "$CLIENT_PROFILE/nc_ack.txt" \
    "$CLIENT_PROFILE/nc_client.txt"
  check_settings || status=1
  exit $status
}
trap cleanup EXIT INT TERM

# --- the helper mod, signed with a key made here -------------------------------------------------------
rm -rf "$CAM"
mkdir -p "$CAM/@NavesCam/addons" "$CAM/@NavesCam/keys"
(cd "$CAM" && dayzmake keygen -f NavesCam >/dev/null)
cp "$CAM/NavesCam.bikey" "$CAM/@NavesCam/keys/"
dayzmake build -f -k "$CAM/NavesCam.biprivatekey" "$HERE/NavesCam" "$CAM/@NavesCam/addons/NavesCam.pbo" >"$OUT/cam-build.log" 2>&1 \
  || { cat "$OUT/cam-build.log" >&2; die "the helper mod did not build"; }

# --- the server tree -----------------------------------------------------------------------------------
read -r GAME QUERY _ < <("$SCRIPTS/free-ports.sh" 3)
echo "ports: game $GAME, query $QUERY"
SERVER_SRC=$("$SCRIPTS/find-dayzserver.sh")
"$SCRIPTS/make-server-tree.sh" "$TREE" "$SERVER_SRC" >/dev/null
ln -sfn "$BUILD/$MOD_NAME" "$TREE/$MOD_NAME"
ln -sfn "$CAM/@NavesCam" "$TREE/@NavesCam"
tree_mods "$TREE" # the links and keys of the mods the build needs
cp "$BUILD/$MOD_NAME"/keys/*.bikey "$CAM/NavesCam.bikey" "$TREE/keys/"
rm -rf "${TREE:?}/mpmissions/dayzOffline.$WORLD"
cp -r "$MISSION" "$TREE/mpmissions/dayzOffline.$WORLD"

# noon and clear weather in the server's copy of the mission (the build's own init.c stays as it is)
awk '
  /^void main\(\)/ { in_main = 1 }
  in_main && /^}/ {
    print "\tGetGame().GetWorld().SetDate(2026, 7, 17, 12, 0);"
    print "\tWeather weather = GetGame().GetWeather();"
    print "\tweather.MissionWeather(true);"
    print "\tweather.GetOvercast().SetLimits(0, 0);"
    print "\tweather.GetRain().SetLimits(0, 0);"
    print "\tweather.GetFog().SetLimits(0, 0);"
    print "\tweather.GetOvercast().Set(0, 0, 86400);"
    print "\tweather.GetRain().Set(0, 0, 86400);"
    print "\tweather.GetFog().Set(0, 0, 86400);"
    print "\tweather.SetDynVolFogDistanceDensity(0, 0);"
    print "\tweather.SetDynVolFogHeightDensity(0, 0);"
    in_main = 0
  }
  { print }
' "$MISSION/init.c" >"$TREE/mpmissions/dayzOffline.$WORLD/init.c"
grep -q 'MissionWeather' "$TREE/mpmissions/dayzOffline.$WORLD/init.c" || die "could not patch main() in $MISSION/init.c"

cat >"$TREE/serverDZ.cfg" <<CFG
hostname = "naves-ingame-check";
password = "";
passwordAdmin = "";
maxPlayers = 4;
verifySignatures = 2;
forceSameBuild = 1;
disableVoN = 1;
shardId = "123abc";
disablePersonalLight = 1;
lightingConfig = 0;
serverTime = "2026/7/17/12/0";
serverTimeAcceleration = 1;
serverNightTimeAcceleration = 1;
serverTimePersistent = 0;
guaranteedUpdates = 1;
instanceId = 1;
steamQueryPort = $QUERY;
BattlEye = 0;
storageAutoFix = 1;
class Missions
{
    class DayZ
    {
        template = "dayzOffline.$WORLD";
    };
};
CFG

# --- start the server ----------------------------------------------------------------------------------
(cd "$TREE" && ulimit -c 0 && exec setsid ./DayZServer -config=serverDZ.cfg -profiles=profiles \
  "$(mod_option "$MOD_NAME" @NavesCam)" -port="$GAME" -nosplash -nopause -dologs >"$OUT/server.log" 2>&1) &
SERVER_PID=$!
echo "server pid $SERVER_PID"
ready=0
for _ in $(seq 1 90); do
  kill -0 "$SERVER_PID" 2>/dev/null || die "the server stopped, see $OUT/server.log and $TREE/profiles"
  if grep -qs 'Module: Mission; loaded' "$TREE"/profiles/script_*.log; then ready=1; break; fi
  sleep 2
done
[ $ready -eq 1 ] || die "the server did not load the mission in 180 s, see $TREE/profiles"

# --- the game window's size ------------------------------------------------------------------------------
# The client draws its window at the size in the player's DayZ.cfg since its update of 2026-11-30, whatever
# the headless output is: a shot of the whole output would photograph the corner of the window. The output is
# made that size instead. The file is only read; 1280x720 when it has no usable pair of values.
window_size() {
  local cfg=$1 w h
  [ -f "$cfg" ] || { echo 1280x720; return; }
  w=$(sed -n 's/^[[:space:]]*WindowWidth[[:space:]]*=[[:space:]]*\([0-9][0-9]*\)[[:space:]]*;.*$/\1/p' "$cfg" | head -n 1)
  h=$(sed -n 's/^[[:space:]]*WindowHeight[[:space:]]*=[[:space:]]*\([0-9][0-9]*\)[[:space:]]*;.*$/\1/p' "$cfg" | head -n 1)
  if [ -n "$w" ] && [ -n "$h" ] && [ "$w" -ge 320 ] && [ "$w" -le 7680 ] && [ "$h" -ge 240 ] && [ "$h" -le 4320 ]
  then
    echo "${w}x${h}"
  else
    echo 1280x720
  fi
}

WINDOW=$(window_size "$DOCS/DayZ.cfg")
if [ -n "${RES:-}" ]; then
  echo "game window $WINDOW (from DayZ.cfg), keeping your RES=$RES"
else
  echo "game window $WINDOW (from DayZ.cfg)"
  export RES=$WINDOW
fi
export SHOT_SIZE=$WINDOW

# --- the client's sound and GPU ----------------------------------------------------------------------------
# No sink is made here (see audio.sh, client_env.sh): by default the client has no sound driver; sinks that
# killed earlier runs left behind are removed first. sway and the game use one GPU.
clear_orphan_sinks
use_game_audio || exit 1
use_game_gpu || exit 1

# --- start the client, only inside headless sway -------------------------------------------------------
link_mods "$INSTALL" || die "the mod links for the client could not be made"
for m in "$MOD_NAME" @NavesCam; do
  target=$INSTALL/$m
  [ ! -e "$target" ] && [ ! -L "$target" ] || die "$target exists; remove it first (a leftover link?)"
  case $m in @NavesCam) source=$CAM/@NavesCam ;; *) source=$BUILD/$m ;; esac
  ln -s "$source" "$target"
  LINKS+=("$target")
  LINK_TARGETS+=("$source")
done
rm -rf "$STATE"
START_TIME=$(date +%s)
START_OUTCOME=failed_to_start
"$SCRIPTS/dayz-client-headless.sh" start "$STATE" "$(mod_option "$MOD_NAME" @NavesCam)" -connect=127.0.0.1 -port="$GAME"
START_OUTCOME=timeout
connected=0
seen=0
for _ in $(seq 1 120); do
  has_connected=0 kicked=0 alive=0 sway_alive=0
  grep -qs 'has connected' "$TREE"/profiles/DayZServer_*.RPT && has_connected=1
  grep -qs 'kicked' "$TREE"/profiles/DayZServer_*.RPT && kicked=1
  [ -z "$(own_clients)" ] || { alive=1; seen=1; }
  kill -0 "$(cat "$STATE/sway.pid" 2>/dev/null)" 2>/dev/null && sway_alive=1
  outcome=$(classify_wait $has_connected $kicked $seen $alive $sway_alive)
  case $outcome in
    connected) connected=1; START_OUTCOME=connected; break ;;
    kicked) START_OUTCOME=kicked; die "the server kicked the client, see $TREE/profiles" ;;
    crashed) START_OUTCOME=crashed; die "the client died before it connected, see $STATE and $CLIENT_PROFILE" ;;
    failed_to_start) START_OUTCOME=failed_to_start; die "the client did not start (sway is gone), see $STATE/sway.log" ;;
  esac
  sleep 5
done
[ $connected -eq 1 ] || die "the client did not connect in 10 minutes, see $STATE and $CLIENT_PROFILE"

# --- the shots -----------------------------------------------------------------------------------------
cp "$SITES" "$OUT/sites.json"
python3 -I "$HERE/drive.py" "$SITES" "$OUT" "$TREE/profiles" "$CLIENT_PROFILE" "$STATE" "$@"
echo "done: $OUT/index.md, $OUT/sheet*.png"
