# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The player's key presets for run.sh (sourced, not run). The run starts the client without the player's mods, and
# the game then rewrites Documents/DayZ/*.dayz_preset_*.xml without the key entries of those mods. So the run copies
# the folder first and puts such a file back afterwards, but only when nobody but the run's own client can have
# written it. RUN_TOKEN is the run's mark: run.sh starts its client with NAVES_INGAME_RUN set to it. NAVES_PROC_ROOT (default /proc), NAVES_PRESET_RECHECK and NAVES_PRESET_INTERVAL (seconds) exist for the
# tests.
#
# How "nobody else" is known. The client writes the file when it starts and may write it once more when it ends, so
# the file's contents while the client runs say nothing. Instead a watch looks at the DayZ clients every two seconds
# from the copy on, and when the run's own client is gone it records the presets as that client left them
# (<out>/presets-watch/left). A preset is put back only if all of this holds: the watch ran to the end; no client
# that is not this run's was seen at any time or runs now (it may have saved bindings the player wants, and have
# ended again); the run's client was seen and has ended; the file is still as recorded. Anything else is doubt, and
# then the file stays as it is, the copy is kept under a name no later run removes, and the run fails.

# lock_run <docs>: holds a lock on the folder itself, on descriptor 9, until the run's process ends: one run at a
# time per user and profile folder, whatever its out folder. Children that stay (server, client, watch) must be
# started with 9<&-.
lock_run() {
  exec 9<"$1" || return 1
  if ! flock -n 9; then
    echo "error: another in-game check is running with $1; wait until it has ended" >&2
    return 1
  fi
}

# Copies the files of <docs> to <out>/documents-before. An older copy with a preset that is not the same as the one
# in <docs> (not put back, or the run was killed) may be the only one left of the player's version: it is renamed to
# <out>/documents-kept.* first, and when that fails nothing is done. Names what a killed run left of a restore.
copy_documents() {
  local docs=$1 before=$2/documents-before f kept
  for f in "$docs"/.naves-restore.*; do
    [ ! -e "$f" ] || echo "note: $f is left from a run that was killed while it put a preset back; remove it by hand"
  done
  for f in "$before"/*.dayz_preset_*.xml; do
    [ -f "$f" ] || continue
    cmp -s -- "$f" "$docs/${f##*/}" && continue
    if ! kept=$(_keep_copy "$2"); then
      echo "error: cannot keep $before, the copy of an earlier run, under another name; it is left as it is" >&2
      return 1
    fi
    echo "the copy of an earlier run differs from the player's presets, kept in $kept"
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
  kept=$(mktemp -d "$1/documents-kept.XXXXXX") || return 1
  if ! mv -T -- "$1/documents-before" "$kept"; then
    rmdir -- "$kept"
    return 1
  fi
  echo "$kept"
}

# The pids of the running DayZ clients and their wrappers (Steam runtime, Proton), from anybody. A zombie is none,
# and neither is a shell that only names the program in a command string (`sh -c '... DayZ_x64.exe'`): what such a
# shell starts is found by itself. Anything else that names it counts.
running_clients() {
  local proc=${NAVES_PROC_ROOT:-/proc} pid stat
  for pid in $(pgrep -f '[D]ayZ(Diag)?_x64\.exe'); do
    { read -r stat <"$proc/$pid/stat"; } 2>/dev/null || continue
    case ${stat##*) } in Z* | X*) continue ;; esac
    ! _names_it_only "$proc/$pid" "$stat" || continue
    echo "$pid"
  done
  return 0
}

_names_it_only() {
  local comm=${2#*\(} arg
  local -a argv=()
  case ${comm%)*} in sh | bash | dash | zsh | fish | ksh | mksh) ;; *) return 1 ;; esac
  { mapfile -d '' argv <"$1/cmdline"; } 2>/dev/null || return 1
  for arg in "${argv[@]:1}"; do
    case $arg in
      --*) ;;
      -*c*) return 0 ;;
      -* | +*) ;;
      *) return 1 ;; # a script and its arguments: a wrapper
    esac
  done
  return 1
}

_env_has() { grep -qzxF -- "$2" "$1/environ" 2>/dev/null; }

# Is <pid> the run's own? By what it inherited from the run's start of the client (our headless sway's
# WAYLAND_DISPLAY, or the run's mark NAVES_INGAME_RUN, which the wrappers keep), or because a parent of it has the mark
# or was counted as ours (some wrappers have an environment that cannot be read). No process of anybody else can have
# either: the mark is new for every run.
_is_ours() {
  local proc=${NAVES_PROC_ROOT:-/proc} pid=$1 display=$2 own=$3 stat depth=0
  [ -z "$display" ] || ! _env_has "$proc/$pid" "WAYLAND_DISPLAY=$display" || return 0
  while [ "$pid" -gt 1 ] && [ "$depth" -lt 64 ]; do
    [ -z "${RUN_TOKEN:-}" ] || ! _env_has "$proc/$pid" "NAVES_INGAME_RUN=$RUN_TOKEN" || return 0
    ! grep -qxF -- "$pid" "$own" 2>/dev/null || return 0
    { read -r stat <"$proc/$pid/stat"; } 2>/dev/null || return 1
    read -r _ pid _ <<<"${stat##*) }"
    depth=$((depth + 1))
  done
  return 1
}

# Prints "own <pid>" or "foreign <pid>" for each running DayZ client (running_clients). Ours are those of _is_ours
# (<state>/wayland-display names our sway's display); a pid once seen as ours stays ours (<watch>/own-pids), as a
# process that exits loses its environment. Another one counts as foreign only if it is still there a moment later.
# Notes "<kind> <pid> <name>" in <watch>/counted.
dayz_clients() {
  local state=$1 watch=$2 proc=${NAVES_PROC_ROOT:-/proc} display='' pid stat comm kind
  [ ! -r "$state/wayland-display" ] || read -r display <"$state/wayland-display"
  for pid in $(running_clients); do
    kind=own
    if ! _is_ours "$pid" "$display" "$watch/own-pids"; then
      sleep "${NAVES_PRESET_RECHECK:-1}"
      running_clients | grep -xF -- "$pid" >/dev/null || continue
      _is_ours "$pid" "$display" "$watch/own-pids" || kind=foreign
    fi
    [ "$kind" != own ] || echo "$pid" >>"$watch/own-pids"
    comm='?'
    if { read -r stat <"$proc/$pid/stat"; } 2>/dev/null; then
      comm=${stat#*\(}
      comm=${comm%)*}
    fi
    echo "$kind $pid $comm" >>"$watch/counted"
    echo "$kind $pid"
  done
  return 0
}

# report_clients <out>: one line with what the run counted as its own client and as somebody else's.
report_clients() {
  local kind list own='' foreign=''
  for kind in own foreign; do
    list=$(sed -n "s/^$kind \([0-9]*\) \(.*\)$/\1 (\2)/p" "$1/presets-watch/counted" 2>/dev/null \
      | sort -n -u -k1,1 | paste -sd, - | sed 's/,/, /g')
    printf -v "$kind" '%s' "${list:-none}"
  done
  echo "DayZ client processes counted as this run's: $own; as not this run's: $foreign"
}

# wait_own_gone <state> <out> [seconds]: waits until no process of the run's own client is left (30 s at most).
wait_own_gone() {
  local i look
  mkdir -p "$2/presets-watch" || return 1
  for ((i = 0; i < ${3:-30}; i++)); do
    look=$(dayz_clients "$1" "$2/presets-watch")
    case $look in *own\ *) sleep 1 ;; *) return 0 ;; esac
  done
  return 1
}

# One look of the watch: notes a foreign client, and records the presets once the run's client is gone.
preset_tick() {
  local watch=$2/presets-watch
  mkdir -p "$watch"
  _note_look "$1" "$watch" "$(dayz_clients "$3" "$watch")"
}

# _note_look <docs> <watch> <output of dayz_clients>
_note_look() {
  local docs=$1 watch=$2 kind pid alive=0
  while read -r kind pid; do
    case $kind in
      own) alive=1 && : >"$watch/seen" ;;
      foreign) echo "$pid" >>"$watch/foreign" ;;
    esac
  done <<<"$3"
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
    trap '' INT TERM HUP PIPE
    set +e
    while [ ! -e "$2/presets-watch/stop" ] && kill -0 $$ 2>/dev/null; do
      preset_tick "$@"
      sleep "${NAVES_PRESET_INTERVAL:-2}"
    done
  ) 9<&- &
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
  local look
  local -a left_alone=() reasons=()
  mkdir -p "$watch"
  look=$(dayz_clients "$state" "$watch") # one look for everybody's clients
  _note_look "$docs" "$watch" "$look"
  if [ -e "$watch/foreign" ]; then
    why="a DayZ client that is not this run's ran during the run or runs now"
  elif [[ $look == *"own "* ]]; then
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
    elif ! { tmp=$(mktemp "$docs/.naves-restore.XXXXXX") && cp -p -- "$f" "$tmp"; }; then
      reasons+=("the copy could not be written back")
    elif [ -n "$(dayz_clients "$state" "$watch")" ]; then # again, right before the rename
      reasons+=("a DayZ client appeared just now")
    elif mv -fT -- "$tmp" "$now"; then
      echo "put back $name as it was before the run (the game had rewritten it)"
      continue
    else
      reasons+=("the copy could not be written back")
    fi
    [ -z "$tmp" ] || rm -f -- "$tmp"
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
