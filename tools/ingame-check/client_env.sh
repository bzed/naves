# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The environment of the test client for run.sh (sourced, not run): its sound (NAVES_GAME_AUDIO), the one GPU
# that sway and the game use (NAVES_GAME_GPU) and the log of every start (starts.tsv). Nothing here writes to the
# Wine prefix, makes a sink or restarts wireplumber or pipewire. NAVES_SYSFS_ROOT (default /sys) and
# NAVES_DEV_ROOT (default /dev) exist for the tests, which pass a fake tree.

# shellcheck source=tools/ingame-check/audio.sh
. "$(dirname "${BASH_SOURCE[0]}")/audio.sh"

# Prints the PCI address of the GPU to use. NAVES_GAME_GPU wins when set. Otherwise: among the
# $sys/class/drm/card<N> whose PCI device has a render node, the one with the most video memory
# (mem_info_vram_total: a discrete card has its own, the CPU's integrated GPU has a small carve-out), then the one
# with boot_vga=1, then the lowest card number. Fails with a message on stderr when there is no GPU.
pick_gpu() {
  local sys=${NAVES_SYSFS_ROOT:-/sys} dev=${NAVES_DEV_ROOT:-/dev} card pci addr vram boot best='' best_vram=-1 best_boot=-1
  if [ -n "${NAVES_GAME_GPU:-}" ]; then
    printf '%s\n' "$NAVES_GAME_GPU"
    return 0
  fi
  for card in "$sys"/class/drm/card[0-9]*; do
    case ${card##*/} in card*[!0-9]*) continue ;; esac
    [ -e "$card/device" ] || continue
    pci=$(readlink -f "$card/device") || continue
    addr=${pci##*/}
    [ -e "$dev/dri/by-path/pci-$addr-render" ] || continue
    vram=0
    [ -r "$pci/mem_info_vram_total" ] && read -r vram <"$pci/mem_info_vram_total"
    case $vram in '' | *[!0-9]*) vram=0 ;; esac
    boot=0
    [ -r "$pci/boot_vga" ] && read -r boot <"$pci/boot_vga"
    case $boot in 1) ;; *) boot=0 ;; esac
    # the first card of the lowest number wins a tie, as the glob is sorted
    if [ "$vram" -gt "$best_vram" ] || { [ "$vram" -eq "$best_vram" ] && [ "$boot" -gt "$best_boot" ]; }; then
      best=$addr best_vram=$vram best_boot=$boot
    fi
  done
  if [ -z "$best" ]; then
    echo "error: no GPU with a render node found below $sys/class/drm; set NAVES_GAME_GPU to a PCI address" >&2
    return 1
  fi
  printf '%s\n' "$best"
}

# Exports WLR_RENDER_DRM_DEVICE (for sway) and MESA_VK_DEVICE_SELECT (for the game's Vulkan), and sets GAME_GPU to
# the address. Fails with a clear message when the address has no render node or no vendor and device id.
use_game_gpu() {
  local sys=${NAVES_SYSFS_ROOT:-/sys} dev=${NAVES_DEV_ROOT:-/dev} addr node vendor device
  addr=$(pick_gpu) || return 1
  node=$dev/dri/by-path/pci-$addr-render
  if [ ! -e "$node" ]; then
    echo "error: $node does not exist: no render node for the GPU $addr (NAVES_GAME_GPU)" >&2
    return 1
  fi
  if ! read -r vendor <"$sys/bus/pci/devices/$addr/vendor" 2>/dev/null \
    || ! read -r device <"$sys/bus/pci/devices/$addr/device" 2>/dev/null; then
    echo "error: cannot read the vendor and device id of $addr below $sys/bus/pci/devices" >&2
    return 1
  fi
  vendor=${vendor#0x}
  device=${device#0x}
  export WLR_RENDER_DRM_DEVICE=$node
  export MESA_VK_DEVICE_SELECT=$vendor:$device
  GAME_GPU=$addr
  echo "the client and sway use the GPU $addr ($vendor:$device, $node)"
}

# NAVES_GAME_AUDIO=off (default): the client's Wine gets no sound driver, for this process only, by
# WINEDLLOVERRIDES (an existing value is kept and extended); no PULSE_SINK is set. on: the game plays into
# NAVES_GAME_SINK or the default output (use_game_sink of audio.sh). Sets GAME_AUDIO to the mode.
use_game_audio() {
  GAME_AUDIO=${NAVES_GAME_AUDIO:-off}
  case $GAME_AUDIO in
    off)
      export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:+$WINEDLLOVERRIDES;}winepulse.drv,winealsa.drv=d"
      unset PULSE_SINK
      echo "the client runs without sound (WINEDLLOVERRIDES=$WINEDLLOVERRIDES)"
      ;;
    on) use_game_sink ;;
    *)
      echo "error: NAVES_GAME_AUDIO is '$GAME_AUDIO', it must be off or on" >&2
      return 1
      ;;
  esac
}

# classify_wait <connected> <kicked> <client_seen> <client_alive> <sway_alive> (each 1 or 0): one poll of the wait for
# the client to connect. Prints the outcome when it is decided, nothing while the wait goes on: connected;
# kicked (the server kicked the client); crashed (a client that was seen is gone); failed_to_start (no client was
# ever seen and sway is gone, e.g. it refused the render device).
classify_wait() {
  local connected=$1 kicked=$2 seen=$3 alive=$4 sway=$5
  if [ "$connected" = 1 ]; then echo connected
  elif [ "$kicked" = 1 ]; then echo kicked
  elif [ "$seen" = 1 ] && [ "$alive" = 0 ]; then echo crashed
  elif [ "$seen" = 0 ] && [ "$sway" = 0 ]; then echo failed_to_start
  fi
}

# final_outcome <outcome> <exit status of the run> <client alive 1|0>: a start that connected, whose run failed
# and whose client is gone, crashed; every other outcome stands.
final_outcome() {
  if [ "$1" = connected ] && [ "$2" -ne 0 ] && [ "$3" = 0 ]; then echo crashed; else echo "$1"; fi
}

# record_start <out dir> <outcome> [log file] [start epoch seconds] [client profile dir]: appends one line to
# <out dir>/starts.tsv: UTC time of the start of the client, audio mode, GPU, outcome (connected, kicked, crashed,
# failed_to_start, timeout), and for a crash the last lines of the log file (tabs and newlines made spaces,
# joined with " | ") and the newest crash_*.log or *.RPT of the profile dir that is newer than the start.
record_start() {
  local out=$1 outcome=$2 log=${3:-} start=${4:-} prof=${5:-} tail='' newest=''
  if [ "$outcome" = crashed ]; then
    if [ -n "$log" ] && [ -f "$log" ]; then
      tail=$(tail -n 5 -- "$log" | tr '\t\r' '  ' | paste -sd'|' - | sed 's/|/ | /g')
      tail="$tail ($log)"
    fi
    if [ -n "$start" ] && [ -d "$prof" ]; then
      newest=$(find "$prof" -maxdepth 1 -type f \( -name 'crash_*.log' -o -name '*.RPT' \) -newermt "@$start" \
        -printf '%T@ %p\n' 2>/dev/null | sort -n | tail -n 1 | cut -d' ' -f2-)
      [ -z "$newest" ] || tail="$tail [newest: $newest]"
    fi
  fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$(date -u ${start:+-d "@$start"} +%Y-%m-%dT%H:%M:%SZ)" "${GAME_AUDIO:-?}" \
    "${GAME_GPU:-?}" "$outcome" "$tail" >>"$out/starts.tsv"
}
