# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The player's key presets for run.sh (sourced, not run). The run starts the client without the player's mods, and
# the game then rewrites Documents/DayZ/*.dayz_preset_*.xml without the key entries of those mods. So the run copies
# the folder first and puts such a file back afterwards, but only when nobody but the run's own client can have
# written it. NAVES_PROC_ROOT (default /proc), NAVES_PRESET_RECHECK and NAVES_PRESET_INTERVAL (seconds) exist for the
# tests.
#
# How "nobody else" is known. The client writes the file when it starts and may write it once more when it ends, so
# the file's contents while the client runs say nothing. Instead a watch looks at the DayZ clients every two seconds
# from the copy on, and when the run's own client is gone it records the presets as that client left them
# (<out>/presets-watch/left). A preset is put back only if all of this holds: the watch ran to the end; no client
# that is not this run's was seen at any time or runs now (it may have saved bindings the player wants, and have
# ended again); the run's client was seen and has ended; the file is still as recorded. Anything else is doubt, and
# then the file stays as it is, the copy is kept under a name no later run removes, and the run fails.

# Copies the files of <docs> to <out>/documents-before. An older copy with a preset that is not the same as the one
# in <docs> (not put back, or the run was killed) may be the only one left of the player's version: it is renamed to
# <out>/documents-kept.* first.
copy_documents() {
  local docs=$1 before=$2/documents-before f
  for f in "$before"/*.dayz_preset_*.xml; do
    [ -f "$f" ] || continue
    cmp -s -- "$f" "$docs/${f##*/}" && continue
    echo "the copy of an earlier run differs from the player's presets, kept in $(_keep_copy "$2")"
    break
  done
  rm -rf -- "$before"
  mkdir -p "$before" || return 1
  for f in "$docs"/*; do
    if [ -f "$f" ]; then cp -p -- "$f" "$before/" || return 1; fi
  done
}

# Renames <out>/documents-before to a new <out>/documents-kept.* and prints that path.
_keep_copy() {
  local kept
  kept=$(mktemp -d "$1/documents-kept.XXXXXX") && mv -T -- "$1/documents-before" "$kept" && echo "$kept"
}

# Prints "own <pid>" or "foreign <pid>" for each running DayZ client. Ours carry the WAYLAND_DISPLAY of the run's
# headless sway (<state>/wayland-display); a pid once seen as ours stays ours (<watch>/own-pids), as a process that
# exits loses its environment. Another one counts as foreign only if it is still alive, and not a zombie, a moment
# later.
dayz_clients() {
  local state=$1 watch=$2 proc=${NAVES_PROC_ROOT:-/proc} display='' pid stat
  [ ! -r "$state/wayland-display" ] || read -r display <"$state/wayland-display"
  for pid in $(pgrep -f '[D]ayZ(Diag)?_x64\.exe'); do
    if _has_display "$proc/$pid/environ" "$display"; then
      echo "$pid" >>"$watch/own-pids"
    elif ! grep -qxF -- "$pid" "$watch/own-pids" 2>/dev/null; then
      sleep "${NAVES_PRESET_RECHECK:-1}"
      { read -r stat <"$proc/$pid/stat"; } 2>/dev/null || continue
      case ${stat##*) } in Z* | X*) continue ;; esac
      if _has_display "$proc/$pid/environ" "$display"; then
        echo "$pid" >>"$watch/own-pids"
      else
        echo "foreign $pid"
        continue
      fi
    else
      # one of ours, seen before: alive unless it is a zombie
      { read -r stat <"$proc/$pid/stat"; } 2>/dev/null || continue
      case ${stat##*) } in Z* | X*) continue ;; esac
    fi
    echo "own $pid"
  done
  return 0
}

_has_display() {
  [ -n "$2" ] && grep -qzxF -- "WAYLAND_DISPLAY=$2" "$1" 2>/dev/null
}

# One look of the watch: notes a foreign client, and records the presets once the run's client is gone.
preset_tick() {
  local docs=$1 out=$2 state=$3 watch=$2/presets-watch kind pid alive=0
  mkdir -p "$watch"
  while read -r kind pid; do
    case $kind in
      own) alive=1 && : >"$watch/seen" ;;
      foreign) echo "$pid" >>"$watch/foreign" ;;
    esac
  done < <(dayz_clients "$state" "$watch")
  if [ "$alive" = 1 ]; then
    rm -rf -- "$watch/left" # it was not gone after all
  elif [ -e "$watch/seen" ] && [ ! -d "$watch/left" ]; then
    _record_left "$docs" "$watch"
  fi
}

_record_left() {
  local docs=$1 watch=$2 f
  rm -rf -- "$watch/left.tmp"
  mkdir "$watch/left.tmp" || return 1
  for f in "$docs"/*.dayz_preset_*.xml; do
    if [ -f "$f" ]; then cp -p -- "$f" "$watch/left.tmp/" || return 1; fi
  done
  mv -- "$watch/left.tmp" "$watch/left"
}

# start_preset_watch <docs> <out> <state>: the watch in the background. It ignores the signals of a Ctrl-C, so that
# it is still there when the run cleans up, and ends with stop_preset_watch or with the run.
start_preset_watch() {
  rm -rf -- "$2/presets-watch"
  mkdir -p "$2/presets-watch" || return 1
  (
    trap '' INT TERM HUP
    set +e
    while [ ! -e "$2/presets-watch/stop" ] && kill -0 $$ 2>/dev/null; do
      preset_tick "$@"
      sleep "${NAVES_PRESET_INTERVAL:-2}"
    done
  ) &
  PRESET_WATCH_PID=$!
}

# stop_preset_watch <out>: sets PRESET_WATCH_OK=1 when the watch was still running, else 0.
stop_preset_watch() {
  PRESET_WATCH_OK=0
  [ -n "${PRESET_WATCH_PID:-}" ] || return 0
  ! kill -0 "$PRESET_WATCH_PID" 2>/dev/null || PRESET_WATCH_OK=1
  : >"$1/presets-watch/stop"
  wait "$PRESET_WATCH_PID" 2>/dev/null || true # its status says nothing: a killed watch was not running above
  PRESET_WATCH_PID=
}

# restore_presets <docs> <out> <state>, after the run's client has ended and the watch is stopped: puts back every
# preset of the copy that differs, with its time, or says why not (see the top of this file) and returns 1.
restore_presets() {
  local docs=$1 out=$2 state=$3 watch=$2/presets-watch before=$2/documents-before f name now why='' tmp kept
  local -a left_alone=() reasons=()
  preset_tick "$docs" "$out" "$state"
  if [ -e "$watch/foreign" ]; then
    why="a DayZ client that is not this run's ran during the run or runs now"
  elif dayz_clients "$state" "$watch" | grep '^own ' >/dev/null; then
    why="this run's client is still running"
  elif [ "${PRESET_WATCH_OK:-0}" != 1 ]; then
    why="the watch of the clients did not run to the end"
  elif [ ! -d "$watch/left" ]; then
    why="this run's client was never seen, so the change is not known to be its"
  fi
  for f in "$before"/*.dayz_preset_*.xml; do
    [ -f "$f" ] || continue
    name=${f##*/}
    now=$docs/$name
    [ -f "$now" ] && cmp -s -- "$f" "$now" && continue
    tmp=
    if [ -n "$why" ]; then
      reasons+=("$why")
    elif [ -L "$now" ]; then
      reasons+=("it is a link")
    elif ! _as_left "$now" "$watch/left/$name"; then
      reasons+=("it changed after this run's client ended")
    elif tmp=$(mktemp "$docs/.naves-restore.XXXXXX") && cp -p -- "$f" "$tmp" && mv -fT -- "$tmp" "$now"; then
      echo "put back $name as it was before the run (the game had rewritten it)"
      continue
    else
      [ -z "$tmp" ] || rm -f -- "$tmp"
      reasons+=("the copy could not be written back")
    fi
    left_alone+=("$name")
  done
  [ ${#left_alone[@]} -gt 0 ] || return 0
  kept=$(_keep_copy "$out") || kept=$before
  local i
  for i in "${!left_alone[@]}"; do
    echo "ERROR: ${left_alone[$i]} differs and is NOT put back: ${reasons[$i]}. The player's version from before" \
      "the run is $kept/${left_alone[$i]}" >&2
  done
  return 1
}

_as_left() {
  if [ -f "$2" ]; then
    [ -f "$1" ] && cmp -s -- "$1" "$2"
  else
    [ ! -e "$1" ]
  fi
}
