#!/usr/bin/env bash
# needs.sh notes|toolchain <bats file>...: print each file with a case that skips without that, exit 0 when
# any does: the guard is in the file, or in a helper it loads (`load 'common'`, a path from the file's
# directory) where it reaches the file (guarded, below). One call takes every file, and reads a helper shared by many once.
#   notes      the real notes binary (NOTES_BIN). Matched at a line's start, so a quoted guard does not count.
#   toolchain  the pinned rust toolchain (tests/rust.sh --toolchain-ready, prepush_hook.bats).
# Read by tests.yml's picks step (what fail-before's job loads) and by ci_gate.bats' lint (a NOTES_BIN step
# runs every notes file). Why one home: the lint read only the file itself, so the split inbox-triage
# files, guarded by their common.bash, ran in no job and a removed verb stayed green (ar-11167).
case "${1:-}" in
  notes) guard='^ *\[ -n "\$\{NOTES_BIN:-\}" \] \|\| skip "NOTES_BIN' ;;
  toolchain) guard='^[^#]*"\$REPO/tests/rust\.sh" --toolchain-ready' ;;
  *) guard="" ;;
esac
[ -n "$guard" ] && [ $# -ge 2 ] || { echo "usage: needs.sh notes|toolchain <bats file>..." >&2; exit 2; }
shift

# guarded <helper>: the helper's functions that hold the guard. `setup` (also `setup_file` and a line outside
# any function) reaches every file that loads it, any other name only the files that call it. One level is
# read: the file's own `load` lines and calls, not a helper that loads or calls the guarded one.
guarded() {
  guard="$guard" awk '
    /^[A-Za-z_][A-Za-z0-9_]*\(\)/ { fn = $0; sub(/\(.*/, "", fn) }
    $0 ~ ENVIRON["guard"] { print (fn == "" || fn == "setup_file" ? "setup" : fn) }
    /^}/ || /^[A-Za-z_][A-Za-z0-9_]*\(\).*}[ \t]*$/ { fn = "" }
  ' "$1" 2>/dev/null
}

# via_helpers <bats file>...: the files a helper's guard reaches.
via_helpers() {
  local f h fn
  local -A holds=()
  while read -r f h; do
    h=${h%.bash}.bash
    [ -n "${holds[$h]+read}" ] || holds[$h]=$(guarded "$h")
    for fn in ${holds[$h]}; do
      if [ "$fn" = setup ] || grep -qwF -- "$fn" "$f"; then printf '%s\n' "$f"; break; fi
    done
  done < <(grep -HsE '^ *load +' -- "$@" | sed -nE "s#^((.*/)?[^/:]+): *load +['\"]?([A-Za-z0-9_./-]+).*#\1 \2\3#p")
}

found=$({ grep -lsE "$guard" -- "$@"; via_helpers "$@"; } | sort -u)
[ -n "$found" ] && printf '%s\n' "$found"
