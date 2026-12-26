# shellcheck shell=bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The traps of run.sh (sourced, not run): cleanup <exit status>, which the sourcing script defines, runs once and to
# its end, whatever signals arrive. It ends with `exit` and takes the EXIT trap away itself.
#
# Signals are ignored by the first command of each handler, and what the cleanup starts inherits that. A handler does
# not just `exit` to leave the work to the EXIT trap: a signal that lands as a normal end enters that trap would then
# end the shell inside it, with nothing done. So a handler calls the cleanup itself. A second one that lands before
# the signals are ignored finds CLEANING_UP set and returns to the cleanup it interrupted; before it is set, the
# second one does the whole work and never returns.

set_cleanup_traps() {
  CLEANING_UP=
  trap 'trap "" HUP INT PIPE TERM; _cleanup_once 129' HUP
  trap 'trap "" HUP INT PIPE TERM; _cleanup_once 130' INT
  trap 'trap "" HUP INT PIPE TERM; _cleanup_once 141' PIPE
  trap 'trap "" HUP INT PIPE TERM; _cleanup_once 143' TERM
  trap '_cleanup_once $?' EXIT
}

_cleanup_once() {
  [ -z "$CLEANING_UP" ] || return 0
  CLEANING_UP=1
  trap '' HUP INT PIPE TERM
  cleanup "$1"
}
