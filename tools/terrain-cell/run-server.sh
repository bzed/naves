#!/bin/bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
# Starts a DayZ server (8G cap) on a build whose mission init.c runs measure.c, then quits by timeout or Ctrl-C.
# The script log in <out dir>/server/profiles has the NCELL and NROAD lines; feed them to analyse.py.
set -eu -o pipefail
BUILD=$(cd "${1:?usage: run-server.sh <build dir> <out dir>}" && pwd -P)
OUT=${2:?usage: run-server.sh <build dir> <out dir>}
case "$OUT" in /var/tmp/?* | /tmp/?*) ;; *) echo "the out dir must be below /var/tmp or /tmp" >&2; exit 1 ;; esac
SCRIPTS=$HOME/.claude/skills/dayz-dev/scripts
MODS=("$BUILD"/@naves_*); MOD_NAME=$(basename "${MODS[0]}"); WORLD=${MOD_NAME#@naves_}
TREE=$OUT/server
rm -rf "${OUT:?}"; mkdir -p "$OUT"
read -r GAME QUERY _ < <("$SCRIPTS/free-ports.sh" 3)
SERVER_SRC=$("$SCRIPTS/find-dayzserver.sh")
"$SCRIPTS/make-server-tree.sh" "$TREE" "$SERVER_SRC" >/dev/null
ln -sfn "$BUILD/$MOD_NAME" "$TREE/$MOD_NAME"
cp "$BUILD/$MOD_NAME"/keys/*.bikey "$TREE/keys/"
rm -rf "${TREE:?}/mpmissions/dayzOffline.$WORLD"
cp -r "$BUILD/missions/dayzOffline.$WORLD" "$TREE/mpmissions/dayzOffline.$WORLD"
INIT=$TREE/mpmissions/dayzOffline.$WORLD/init.c
{ cat "$(dirname "$0")/measure.c"; awk '/^void main\(\)/ {m=1} m && /^}/ {print "\tNavesMeasure();"; m=0} {print}' "$BUILD/missions/dayzOffline.$WORLD/init.c"; } > "$INIT"
grep -q 'NavesMeasure();' "$INIT"
cat >"$TREE/serverDZ.cfg" <<CFG
hostname = "naves-cell-measure";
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
cd "$TREE"
ulimit -c 0
exec systemd-run --user --scope --quiet -p MemoryMax=8G -p MemorySwapMax=1G \
  ./DayZServer -config=serverDZ.cfg -profiles=profiles "-mod=$MOD_NAME" -port="$GAME" -nosplash -nopause -dologs
