# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# say.sh - the one definition of the status printers every script kept re-typing.
#
#   say <text>     a status line: "<SAY_PREFIX>: text" on stderr when SAY_PREFIX is set, else the text on stdout
#   warn <text>    a warning on stderr: "<SAY_PREFIX>: text" when SAY_PREFIX is set, else "WARN: text"
#   ok <text>      a step that passed, on stdout: "  ok text"
#   log_info, log_ok, log_warn, log_error <text>
#                  the installer log, "[INFO] text" ([OK], [WARN], [ERROR]) with the label coloured,
#                  on stderr, so a function that logs keeps its stdout for the value it returns
#
# SAY_COLOR=1 is the terminal form for a hand-run setup script: say is "==> text" with a bold cyan
# arrow, warn "WARN: text" with a bold yellow label, ok's "ok" is green; it wins over SAY_PREFIX.
# SAY_QUIET=1 drops say, ok, log_info and log_ok; a warning or an error always prints.
# Plain printf and no bash 4 syntax: the installers source this under macOS bash 3.2.

say() {
  [ "${SAY_QUIET:-0}" = 1 ] && return 0
  if [ "${SAY_COLOR:-0}" = 1 ]; then printf '\033[1;36m==>\033[0m %s\n' "$*"
  elif [ -n "${SAY_PREFIX:-}" ]; then printf '%s: %s\n' "$SAY_PREFIX" "$*" >&2
  else printf '%s\n' "$*"; fi
}

warn() {
  if [ "${SAY_COLOR:-0}" = 1 ]; then printf '\033[1;33mWARN:\033[0m %s\n' "$*" >&2
  elif [ -n "${SAY_PREFIX:-}" ]; then printf '%s: %s\n' "$SAY_PREFIX" "$*" >&2
  else printf 'WARN: %s\n' "$*" >&2; fi
}

ok() {
  [ "${SAY_QUIET:-0}" = 1 ] && return 0
  if [ "${SAY_COLOR:-0}" = 1 ]; then printf '  \033[32mok\033[0m %s\n' "$*"
  else printf '  ok %s\n' "$*"; fi
}

log_info() { [ "${SAY_QUIET:-0}" = 1 ] || printf '\033[0;34m[INFO]\033[0m %s\n' "$*" >&2; }
log_ok() { [ "${SAY_QUIET:-0}" = 1 ] || printf '\033[0;32m[OK]\033[0m %s\n' "$*" >&2; }
log_warn() { printf '\033[1;33m[WARN]\033[0m %s\n' "$*" >&2; }
log_error() { printf '\033[0;31m[ERROR]\033[0m %s\n' "$*" >&2; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
