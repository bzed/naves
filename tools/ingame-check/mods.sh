# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
# shellcheck shell=bash
# The mods a build needs (build/mods.json), for run.sh: sourced, not run. They load before the map, in the order
# of the file, from links named @naves_dep_<id> (@naves_dep_f<n> for a mod from the mods folder).

DEP_LINKS=()
DEP_DIRS=()
DEP_KEYS=()
DEP_KEY_LINKS=()

# load_mods <build dir> <steam root>: fills the three lists; fails when a mod cannot be found.
load_mods() {
  local found kind first second
  found=$(python3 -I "$(dirname "${BASH_SOURCE[0]}")/mods.py" "$1" "$2") || return 1
  while IFS=$'\t' read -r kind first second; do
    case $kind in
      link) DEP_LINKS+=("$first") DEP_DIRS+=("$second") ;;
      key) DEP_KEYS+=("$first") DEP_KEY_LINKS+=("${DEP_LINKS[-1]}") ;;
    esac
  done <<<"$found"
}

# check_mod_links <install>: whatever is at one of our link names already is not ours to remove.
check_mod_links() {
  local name
  for name in "${DEP_LINKS[@]}"; do
    if [ -e "$1/$name" ] || [ -L "$1/$name" ]; then
      echo "error: $1/$name exists; remove it first (a leftover link?)" >&2
      return 1
    fi
  done
}

# tree_mods <server tree>: the mods' links and keys in the run's own server tree. A key is named after its mod's
# link, so that two mods' keys of one file name are both there. A key of the tree that is a link is the server's own,
# from the Steam install: it stays, and nothing is written through it.
tree_mods() {
  local i key target
  for i in "${!DEP_LINKS[@]}"; do ln -sfn "${DEP_DIRS[i]}" "$1/${DEP_LINKS[i]}"; done
  for i in "${!DEP_KEYS[@]}"; do
    key=${DEP_KEYS[i]}
    target=$1/keys/${DEP_KEY_LINKS[i]#@}-${key##*/}
    [ -L "$target" ] || cp --remove-destination -- "$key" "$target"
  done
}

# link_mods <install>: the links the client needs, each added to LINKS and LINK_TARGETS for the cleanup. The caller
# checks the result, which switches `set -e` off in here: every failure returns.
link_mods() {
  local i
  for i in "${!DEP_LINKS[@]}"; do
    # ln without -f or -n into an existing folder would put the link inside it
    if [ -e "$1/${DEP_LINKS[i]}" ] || [ -L "$1/${DEP_LINKS[i]}" ]; then
      echo "error: a mod link appeared at $1/${DEP_LINKS[i]}; remove it first" >&2
      return 1
    fi
    ln -s -- "${DEP_DIRS[i]}" "$1/${DEP_LINKS[i]}" || { echo "error: cannot link $1/${DEP_LINKS[i]}" >&2; return 1; }
    LINKS+=("$1/${DEP_LINKS[i]}")
    LINK_TARGETS+=("${DEP_DIRS[i]}")
  done
}

# unlink_ours: removes the links of LINKS that still point where this run made them point.
unlink_ours() {
  local i
  for i in "${!LINKS[@]}"; do
    [ -L "${LINKS[i]}" ] && [ "$(readlink -- "${LINKS[i]}")" = "${LINK_TARGETS[i]}" ] && rm -f -- "${LINKS[i]}"
  done
  return 0
}

# mod_option <map mod>...: the -mod= parameter with the mods the build needs first.
mod_option() {
  local IFS=';'
  local all=("${DEP_LINKS[@]}" "$@")
  echo "-mod=${all[*]}"
}
