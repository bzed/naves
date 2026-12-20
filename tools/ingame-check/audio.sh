# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The game's sound output for run.sh (sourced, not run). The run makes no sound output of its own: a silent
# PipeWire sink left behind by a killed run is the suspected cause of the client's audio start crashes. The game
# plays into the sink named in NAVES_GAME_SINK, or into the default output when it is not set. It never restarts
# wireplumber or pipewire.

# Destroys the sinks named naves-ingame-check-<pid> whose process is gone (left by earlier runs that were killed),
# and only those: another name, or a pid that is still alive, is left alone.
clear_orphan_sinks() {
  local id
  command -v pw-dump >/dev/null && command -v pw-cli >/dev/null || return 0
  for id in $(pw-dump 2>/dev/null | python3 -I -c 'import json, os, re, sys
for o in json.load(sys.stdin):
    name = (o.get("info") or {}).get("props", {}).get("node.name", "")
    m = re.fullmatch(r"naves-ingame-check-([0-9]+)", name) if o.get("type", "").endswith("Node") else None
    if m and not os.path.exists("/proc/" + m.group(1)):
        print(o["id"])' 2>/dev/null); do
    pw-cli destroy "$id" >/dev/null 2>&1 || true
  done
  return 0
}

# Points the client at NAVES_GAME_SINK; without the variable the client plays into the default output.
use_game_sink() {
  if [ -n "${NAVES_GAME_SINK:-}" ]; then
    export PULSE_SINK=$NAVES_GAME_SINK
    echo "sound goes to $NAVES_GAME_SINK"
  else
    echo "sound goes to the default output (NAVES_GAME_SINK is not set)"
  fi
}
