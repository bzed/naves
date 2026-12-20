# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The game's sound output for run.sh (sourced, not run). The run makes no sound output of its own, by the
# maintainer's rule. The game plays into the sink named in NAVES_GAME_SINK, or into the default output when it is not
# set. It never restarts wireplumber or pipewire. (The client's crashes are not tied to the sink: they happen on
# real outputs too, as heap corruption and radv "CS rejected".)

# Reads pw-dump's JSON on stdin and prints "<id> <node.name>" for each node: with "orphans", only those named
# naves-ingame-check-<pid> whose process is gone; with "named <name>", only that name. An object that is not shaped
# like a node (props null, a name that is not a string) is skipped, the rest is still read. Exits 1 when the JSON
# does not parse.
_pw_scan() {
  python3 -I -c 'import json, os, re, sys
mode, want = sys.argv[1], sys.argv[2]
try:
    objects = json.load(sys.stdin)
    assert isinstance(objects, list)
except Exception:
    sys.exit(1)
for o in objects:
    try:
        if not str(o.get("type", "")).endswith("Node"):
            continue
        name = ((o.get("info") or {}).get("props") or {}).get("node.name")
        if not isinstance(name, str):
            continue
        if mode == "named":
            hit = name == want
        else:
            m = re.fullmatch(r"naves-ingame-check-([0-9]+)", name)
            hit = bool(m) and not os.path.exists("/proc/" + m.group(1))
        if hit:
            print(o["id"], name)
    except Exception:
        continue' "$1" "${2:-}"
}

# Destroys the sinks named naves-ingame-check-<pid> whose process is gone (left by earlier runs that were killed),
# and only those: another name, or a pid that is still alive, is left alone. Says on stderr what it did, or why it
# did nothing. The process check reads /proc of this PID namespace.
clear_orphan_sinks() {
  local dump found id name
  if ! command -v pw-dump >/dev/null || ! command -v pw-cli >/dev/null; then
    echo "warning: pw-dump or pw-cli not found, orphaned silent sinks were not looked for" >&2
    return 0
  fi
  if ! dump=$(pw-dump 2>/dev/null) || ! found=$(printf '%s' "$dump" | _pw_scan orphans); then
    echo "warning: pw-dump failed or gave no usable output, orphaned silent sinks were not looked for" >&2
    return 0
  fi
  while read -r id name; do
    [ -n "$id" ] || continue
    if pw-cli destroy "$id" >/dev/null 2>&1; then
      echo "destroyed the orphaned sink $name (node $id)" >&2
    else
      echo "warning: could not destroy the orphaned sink $name (node $id)" >&2
    fi
  done <<<"$found"
  return 0
}

# Points the client at NAVES_GAME_SINK; without the variable the client plays into the default output. Warns when
# no sink of that name exists (the game then falls back to the default output) or it cannot be looked up.
use_game_sink() {
  local dump found
  if [ -z "${NAVES_GAME_SINK:-}" ]; then
    echo "sound goes to the default output (NAVES_GAME_SINK is not set)"
    return 0
  fi
  export PULSE_SINK=$NAVES_GAME_SINK
  if ! command -v pw-dump >/dev/null || ! dump=$(pw-dump 2>/dev/null) || ! found=$(printf '%s' "$dump" | _pw_scan named "$NAVES_GAME_SINK"); then
    echo "warning: could not look up NAVES_GAME_SINK=$NAVES_GAME_SINK, the game may play into the default output" >&2
  elif [ -z "$found" ]; then
    echo "warning: no sink named $NAVES_GAME_SINK exists, the game plays into the default output" >&2
  else
    echo "sound goes to $NAVES_GAME_SINK"
  fi
}
