#!/usr/bin/env bash
# needs.sh notes|toolchain <bats file>...: print each file with a case that skips without that, exit 0 when
# any does: the guard is in the file, or in a helper it loads at any depth (`load 'common'`, a path from the loading file's
# directory) where it reaches the file (guarded, below). One call takes every file, and reads a helper's guard once.
#   notes      the real notes binary (NOTES_BIN): a skip without it, or an `if` that runs it when set (day_log.bats).
#              Matched at a line's start, so a quoted guard does not count.
#   toolchain  the pinned rust toolchain (tests/rust.sh --toolchain-ready, prepush_hook.bats).
# Read by tests.yml's fix step (what fail-before's job loads) and by ci_gate.bats' lint (every notes file
# runs in a fast shard, which has NOTES_BIN). Why one home: the lint read only the file itself, so the split inbox-triage
# files, guarded by their common.bash, ran in no job and a removed verb stayed green (ar-11167).
case "${1:-}" in
  notes) guard='^ *(\[ -n "\$\{NOTES_BIN:-\}" \] \|\| skip "NOTES_BIN|if \[ -n "\$\{NOTES_BIN:-\}" \];)' ;;
  toolchain) guard='^[^#]*"\$REPO/tests/rust\.sh" --toolchain-ready' ;;
  *) guard="" ;;
esac
[ -n "$guard" ] && [ $# -ge 2 ] || { echo "usage: needs.sh notes|toolchain <bats file>..." >&2; exit 2; }
shift

# guarded <helper>: the helper's functions that hold the guard. `setup` (also `setup_file` and a line outside
# any function) reaches every file that loads it, any other name only the files that call it. A helper is
# read whole; which files it reaches is via_helpers' walk.
guarded() {
  guard="$guard" awk '
    /^[A-Za-z_][A-Za-z0-9_]*\(\)/ { fn = $0; sub(/\(.*/, "", fn) }
    $0 ~ ENVIRON["guard"] { print (fn == "" || fn == "setup_file" ? "setup" : fn) }
    /^}/ || /^[A-Za-z_][A-Za-z0-9_]*\(\).*}[ \t]*$/ { fn = "" }
  ' "$1" 2>/dev/null
}

# loads <file>: the helpers <file> loads, as paths from its own directory with one .bash suffix.
loads() {
  local d=${1%/*} h
  [ "$d" != "$1" ] || d=.
  sed -nE "s#^ *load +['\"]?([A-Za-z0-9_./-]+).*#\1#p" "$1" 2>/dev/null |
    while read -r h; do printf '%s/%s.bash\n' "$d" "${h%.bash}"; done
}

# via_helpers <bats file>...: the files a helper's guard reaches. Each file's loads are walked at any depth
# (a helper that loads a helper), each helper once. A guarded function reaches the file when the file or
# another helper of its walk calls it.
via_helpers() {
  local f h o fn i
  local -A holds=() seen=()
  local -a chain
  for f; do
    chain=() seen=()
    mapfile -t chain < <(loads "$f")
    for h in "${chain[@]}"; do seen[$h]=1; done
    for ((i = 0; i < ${#chain[@]}; i++)); do
      while read -r h; do
        [ -z "${seen[$h]+read}" ] && [ -f "$h" ] || continue
        seen[$h]=1 chain+=("$h")
      done < <(loads "${chain[i]}")
    done
    for h in "${chain[@]}"; do
      [ -n "${holds[$h]+read}" ] || holds[$h]=$(guarded "$h")
      for fn in ${holds[$h]}; do
        if [ "$fn" = setup ]; then printf '%s\n' "$f"; break 2; fi
        for o in "$f" "${chain[@]}"; do
          if [ "$o" != "$h" ] && grep -qwF -- "$fn" "$o" 2>/dev/null; then printf '%s\n' "$f"; break 3; fi
        done
      done
    done
  done
}

found=$({ grep -lsE "$guard" -- "$@"; via_helpers "$@"; } | sort -u)
[ -n "$found" ] && printf '%s\n' "$found"
