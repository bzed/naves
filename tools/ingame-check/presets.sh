# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The player's key presets for run.sh (sourced, not run). The run starts the client without the player's mods, and
# the game then rewrites Documents/DayZ/*.dayz_preset_*.xml without the key entries of those mods. So the run copies
# the folder first and puts such a file back afterwards, but only when nobody but the run's own client can have
# written it. RUN_TOKEN is the run's mark: run.sh starts its client with NAVES_INGAME_RUN set to it. NAVES_PROC_ROOT
# (default /proc), NAVES_PRESET_RECHECK, NAVES_PRESET_INTERVAL and NAVES_PRESET_STOP_WAIT (seconds) exist for the tests.
#
# How "nobody else" is known. The client writes the file when it starts and may write it once more when it ends, so
# the file's contents while the client runs say nothing. Instead a watch looks at the DayZ clients every two seconds
# from the copy on, and when the run's own client is gone it records the presets as that client left them
# (<out>/presets-watch/left). A preset is put back only if all of this holds: the watch ran to the end; no client
# that is not this run's was seen at any time or runs now (it may have saved bindings the player wants, and have
# ended again); the run's client was seen and has ended; the file is still as recorded, also when it is replaced: what
# the swap displaced is compared as well, and goes back if it is something else. Anything else is doubt, and then the
# file stays as it is, the copy is kept under a name no later run removes, and the run fails. The file that a preset
# replaces is kept as well (<out>/documents-replaced.*): the record is made up to two seconds after the client's end,
# and whatever was written until then would be in it.

# lock_run <docs> <out>: holds a lock on each of the two folders themselves, on the descriptors 9 and 8, until the run's
# process ends: one run at a time per user and profile folder, and one per out folder, whatever the other one is (two
# runs in one out folder would mix their copies of the player's files). Children that stay (server, client, watch)
# must be started with 8<&- 9<&-.
lock_run() {
  exec 9<"$1" 8<"$2" || return 1
  _lock_folder 9 "$1" && _lock_folder 8 "$2"
}

_lock_folder() {
  flock -n "$1" && return 0
  echo "error: another in-game check is running with $2; wait until it has ended" >&2
  return 1
}

# exchange_works <folder>: tries `mv --exchange` on two files of its own in a new folder in <folder>, as it depends on
# the coreutils (9.5 or newer) and on the file system. Returns 1 if it does not exchange them.
exchange_works() {
  local try ok=1
  try=$(mktemp -d "$1/.naves-try.XXXXXX") || return 1
  if echo a >"$try/a" && echo b >"$try/b" && mv --exchange -T -- "$try/a" "$try/b" 2>/dev/null \
    && [ "$(cat "$try/a" 2>/dev/null)" = b ] && [ "$(cat "$try/b" 2>/dev/null)" = a ]; then
    ok=0
  fi
  rm -rf -- "$try"
  return "$ok"
}

# remove_trials <docs>, with the lock held: removes the folder that a run killed during exchange_works left in <docs>. It
# is ours when it has the name that mktemp gave it and nothing in it but the two files of the trial, each a plain file
# with one of the trial's letters or still empty. Anything else of that name is only named.
remove_trials() {
  local try
  for try in "$1"/.naves-try.*; do
    [ -e "$try" ] || [ -L "$try" ] || continue
    if _is_trial "$try" && rm -f -- "$try/a" "$try/b" && rmdir -- "$try"; then
      echo "removed $try, left from a run that was killed while it tried to exchange two files"
    else
      echo "note: $try has the name of a trial of an earlier run, but it is not known to be one: look at it" \
        "before you remove it by hand"
    fi
  done
}

_is_trial() {
  local f other
  [[ ${1##*/} =~ ^\.naves-try\.[A-Za-z0-9]{6}$ ]] || return 1
  [ -d "$1" ] && [ ! -L "$1" ] && [ -O "$1" ] || return 1
  other=$(find "$1" -mindepth 1 ! \( -type f \( -path "$1/a" -o -path "$1/b" \) \) -print -quit) || return 1
  [ -z "$other" ] || return 1
  for f in "$1/a" "$1/b"; do
    [ -s "$f" ] || continue
    printf 'a\n' | cmp -s -- - "$f" || printf 'b\n' | cmp -s -- - "$f" || return 1
  done
}

# Copies the files of <docs> to <out>/documents-before. An older copy with a preset that is not the same as the one
# in <docs> (not put back, or the run was killed) may be the only one left of the player's version: it is renamed to
# <out>/documents-kept.* first, and when that fails nothing is done. Names what an earlier run
# left of a restore: that can be the only copy of a version the player saved while the run put the preset back.
copy_documents() {
  local docs=$1 before=$2/documents-before f kept name
  for f in "$docs"/.naves-restore.*; do
    [ -e "$f" ] || continue
    # .naves-restore.<preset>.<six characters>
    name=${f##*/.naves-restore.}
    case $name in *.dayz_preset_*.xml.*) name=$docs/${name%.*} ;; *) name='the preset it belongs to' ;; esac
    echo "note: $f is left from a run that could not finish putting a preset back. It may be a version of the" \
      "player's that is nowhere else: compare it with $name before you remove it by hand"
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
  local comm=${2#*\(} arg skip=0
  local -a argv=()
  case ${comm%)*} in sh | bash | dash | zsh | fish | ksh | mksh) ;; *) return 1 ;; esac
  { mapfile -d '' argv <"$1/cmdline"; } 2>/dev/null || return 1
  for arg in "${argv[@]:1}"; do
    if [ "$skip" = 1 ]; then
      skip=0
      continue
    fi
    case $arg in
      --*) ;;
      -*c*) return 0 ;;
      -*[oO] | +*[oO]) skip=1 ;; # the next one is the name of an option
      -* | +*) ;;
      *) return 1 ;; # a script and its arguments: a wrapper
    esac
  done
  return 1
}

_env_has() { grep -qzxF -- "$2" "$1/environ" 2>/dev/null; }

# Prints the start time of the process of a line of /proc/<pid>/stat (field 22), which tells it from a later one
# with the same pid.
_start_of() {
  local -a fields
  read -r -a fields <<<"${1##*) }" # from field 3 on
  echo "${fields[19]:-}"
}

# Is <pid> the run's own? By what it inherited from the run's start of the client (our headless sway's
# WAYLAND_DISPLAY, or the run's mark NAVES_INGAME_RUN, which the wrappers keep), or because a parent of it has the
# mark or was counted as ours (some wrappers have an environment that cannot be read); <own> has the pids counted,
# each with the start time of its process, as the system gives the number of a process that has ended to another
# one. No process of anybody else can have either: the mark is new for every run.
_is_ours() {
  local proc=${NAVES_PROC_ROOT:-/proc} pid=$1 display=$2 own=$3 stat depth=0
  [ -z "$display" ] || ! _env_has "$proc/$pid" "WAYLAND_DISPLAY=$display" || return 0
  while [ "$pid" -gt 1 ] && [ "$depth" -lt 64 ]; do
    [ -z "${RUN_TOKEN:-}" ] || ! _env_has "$proc/$pid" "NAVES_INGAME_RUN=$RUN_TOKEN" || return 0
    { read -r stat <"$proc/$pid/stat"; } 2>/dev/null || return 1
    ! grep -qxF -- "$pid $(_start_of "$stat")" "$own" 2>/dev/null || return 0
    read -r _ pid _ <<<"${stat##*) }"
    depth=$((depth + 1))
  done
  return 1
}

# Prints "own <pid>" or "foreign <pid>" for each running DayZ client (running_clients). Ours are those of _is_ours
# (<state>/wayland-display names our sway's display); a process once seen as ours stays ours (<watch>/own-pids,
# "<pid> <start time>"), as one that exits loses its environment. Another one counts as foreign only if it is still
# there a moment later. Notes "<kind> <pid> <name>" in <watch>/counted. Returns 1 when a pid of ours could not be
# noted: a later look could take the client for a foreign one, or miss that it is ours.
dayz_clients() {
  local state=$1 watch=$2 proc=${NAVES_PROC_ROOT:-/proc} display='' pid stat comm kind start failed=0
  [ ! -r "$state/wayland-display" ] || read -r display <"$state/wayland-display"
  for pid in $(running_clients); do
    kind=own start=''
    # before the look at whose it is, so that a process that gets the pid in between is not noted
    if { read -r stat <"$proc/$pid/stat"; } 2>/dev/null; then start=$(_start_of "$stat"); fi
    if ! _is_ours "$pid" "$display" "$watch/own-pids"; then
      sleep "${NAVES_PRESET_RECHECK:-1}"
      running_clients | grep -xF -- "$pid" >/dev/null || continue
      _is_ours "$pid" "$display" "$watch/own-pids" || kind=foreign
    fi
    # without a start time it has ended meanwhile
    [ "$kind" != own ] || [ -z "$start" ] || echo "$pid $start" >>"$watch/own-pids" || failed=1
    comm='?'
    if { read -r stat <"$proc/$pid/stat"; } 2>/dev/null; then
      comm=${stat#*\(}
      comm=${comm%)*}
    fi
    echo "$kind $pid $comm" >>"$watch/counted" || : # only for the line at the end
    echo "$kind $pid"
  done
  return "$failed"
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
    look=$(dayz_clients "$1" "$2/presets-watch") || : # restore_presets looks again
    case $look in *own\ *) sleep 1 ;; *) return 0 ;; esac
  done
  return 1
}

# One look of the watch: notes a foreign client, and records the presets once the run's client is gone. Returns 1 when
# something could not be noted.
preset_tick() {
  local watch=$2/presets-watch look
  mkdir -p "$watch" || return 1
  look=$(dayz_clients "$3" "$watch") || return 1
  _note_look "$1" "$watch" "$look"
}

# _note_look <docs> <watch> <output of dayz_clients>; returns 1 when something could not be noted
_note_look() {
  local docs=$1 watch=$2 kind pid alive=0 failed=0
  while read -r kind pid; do
    case $kind in
      own)
        alive=1
        echo "$pid" >"$watch/seen" || failed=1
        ;;
      foreign) echo "$pid" >>"$watch/foreign" || failed=1 ;;
    esac
  done <<<"$3"
  if [ "$alive" = 1 ]; then
    rm -rf -- "$watch/left" || failed=1 # it was not gone after all
  elif [ -e "$watch/seen" ] && [ ! -d "$watch/left" ]; then
    _record_left "$docs" "$watch" || failed=1
  fi
  return "$failed"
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
# it is still there when the run cleans up, and ends with stop_preset_watch or with the run, or with status 1 when it
# cannot note what it sees: nothing is put back then.
start_preset_watch() {
  rm -rf -- "$2/presets-watch"
  mkdir -p "$2/presets-watch" || return 1
  (
    trap '' INT TERM HUP PIPE
    set +e
    while [ ! -e "$2/presets-watch/stop" ] && kill -0 $$ 2>/dev/null; do
      preset_tick "$@" || exit 1
      sleep "${NAVES_PRESET_INTERVAL:-2}"
    done
    exit 0 # by itself: a watch that somebody killed has another status
  ) 8<&- 9<&- &
  PRESET_WATCH_PID=$!
}

# stop_preset_watch <out>: ends the watch. Sets PRESET_WATCH_OK=1 when it was still running and ended by itself, else 0.
# It never waits for long: when the marker cannot be written (the out folder is full or read-only) or the watch does not
# heed it in time, the watch is killed, so that the cleanup goes on to the server and the links.
stop_preset_watch() {
  PRESET_WATCH_OK=0
  [ -n "${PRESET_WATCH_PID:-}" ] || return 0
  if _watch_runs; then
    if { : >"$1/presets-watch/stop"; } 2>/dev/null && _watch_ends "${NAVES_PRESET_STOP_WAIT:-30}"; then
      # it has ended, so this does not wait; it may have been killed only now
      if wait "$PRESET_WATCH_PID" 2>/dev/null; then PRESET_WATCH_OK=1; fi
    else
      echo "warning: the watch of the clients could not be told to stop, killing it ($PRESET_WATCH_PID)" >&2
      ! _watch_runs || kill -KILL "$PRESET_WATCH_PID" 2>/dev/null || true # it ignores TERM
      _watch_ends 5 || true
    fi
  fi
  PRESET_WATCH_PID=
}

# Is the watch still running? Asked of the shell's own jobs, so that a pid used again by another process never counts.
_watch_runs() { [[ $'\n'$(jobs -pr)$'\n' == *$'\n'"$PRESET_WATCH_PID"$'\n'* ]]; }

# _watch_ends <seconds>: waits so long at most for the watch to end.
_watch_ends() {
  local i
  for ((i = 0; i < $1 * 10; i++)); do
    _watch_runs || return 0
    sleep 0.1
  done
  ! _watch_runs
}

# restore_presets <docs> <out> <state>, after the run's client has ended and the watch is stopped: puts back every
# preset of the copy that differs, with its time, or says why not (see the top of this file) and returns 1.
restore_presets() {
  local docs=$1 out=$2 state=$3 watch=$2/presets-watch before=$2/documents-before f name now why='' tmp kept
  local look note
  local -a left_alone=() reasons=()
  mkdir -p "$watch" || why="what runs now could not be noted"
  # one look for everybody's clients
  look=$(dayz_clients "$state" "$watch") || why="what runs now could not be noted"
  _note_look "$docs" "$watch" "$look" || why="what runs now could not be noted"
  if [ -e "$watch/foreign" ] || [[ $look == *"foreign "* ]]; then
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
    tmp='' note=''
    if [ -n "$why" ]; then
      reasons+=("$why")
    elif [ -L "$now" ]; then
      reasons+=("it is a link")
    elif ! _as_left "$now" "$watch/left/$name"; then
      reasons+=("it changed after this run's client ended")
    elif ! { tmp=$(mktemp "$docs/.naves-restore.$name.XXXXXX") && cp -p -- "$f" "$tmp"; }; then
      reasons+=("the copy could not be written back")
    elif ! note=$(_keep_replaced "$now" "$out"); then
      reasons+=("the version it would replace could not be kept")
    elif [ -n "$(dayz_clients "$state" "$watch")" ]; then # again, right before the rename
      reasons+=("a DayZ client appeared just now")
    elif ! _as_left "$now" "$watch/left/$name"; then # again as well
      reasons+=("it changed just now")
    elif [ -z "$note" ]; then
      # a link is never made over a file that is there by now
      if ln -T -- "$tmp" "$now"; then
        rm -f -- "$tmp"
        echo "put back $name as it was before the run (the game had removed it)"
        continue
      elif [ -e "$now" ]; then
        reasons+=("it changed just now")
      else
        reasons+=("the copy could not be written back")
      fi
    elif _swap_in "$tmp" "$now" "$note" "$f" "$out"; then
      echo "put back $name as it was before the run (the game had rewritten it; that version is kept as $note)"
      continue
    else
      reasons+=("$SWAP_WHY")
      tmp= # _swap_in has removed it, or it is a version of the player's
    fi
    [ -z "$note" ] || rm -rf -- "${note%/*}"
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

# _swap_in <tmp> <preset> <kept> <copy> <out>: puts <tmp>, which is the same as <copy>, in the place of the preset, if
# that is still the same as <kept>. The two are exchanged in one step (`mv --exchange`, coreutils 9.5 or newer; it
# changes nothing where the system cannot do it), so there is a preset at any time, and what it really displaced can
# be looked at. A version that somebody saved in the last moment goes back the same way, or by a link when the preset
# has been removed since. If that fails, or displaces a yet newer one, that version is kept in the out folder. Returns
# 1 with the reason in SWAP_WHY.
_swap_in() {
  local tmp=$1 now=$2 kept=$3 copy=$4 out=$5 rescued back=0
  if ! mv --exchange -T -- "$tmp" "$now"; then
    SWAP_WHY="the copy could not be written back"
    rm -f -- "$tmp"
    return 1
  fi
  if cmp -s -- "$tmp" "$kept"; then
    rm -f -- "$tmp"
    return 0
  fi
  SWAP_WHY="it changed just now"
  if mv --exchange -T -- "$tmp" "$now"; then
    ! cmp -s -- "$tmp" "$copy" || back=1
  elif [ ! -e "$now" ] && ln -T -- "$tmp" "$now"; then
    back=1
  fi
  if [ "$back" = 0 ]; then
    if rescued=$(_keep_replaced "$tmp" "$out" "${now##*/}"); then
      rm -f -- "$tmp"
    else
      rescued=$tmp
    fi
    SWAP_WHY+=" (a version that was saved then is not in its place but in $rescued)"
    return 1
  fi
  rm -f -- "$tmp"
  return 1
}

# _keep_replaced <file> <out> [name]: copies a file that is about to be replaced into a new <out>/documents-replaced.*,
# which no run removes, and prints the copy's path (nothing if there is no such file).
_keep_replaced() {
  local dir name=${3:-${1##*/}}
  [ -e "$1" ] || return 0
  dir=$(mktemp -d "$2/documents-replaced.XXXXXX") || return 1
  if ! cp -p -- "$1" "$dir/$name"; then
    rm -rf -- "$dir"
    return 1
  fi
  echo "$dir/$name"
}

_as_left() {
  if [ -f "$2" ]; then
    [ -f "$1" ] && cmp -s -- "$1" "$2"
  else
    [ ! -e "$1" ]
  fi
}
