#!/usr/bin/env bash
# needs.sh notes|toolchain <bats file>: exit 0 when a case of the file skips without that: the guard is in
# the file or in a helper it loads (`load 'common'`, a path from the file's directory).
#   notes      the real notes binary (NOTES_BIN). Matched at a line's start, so a quoted guard does not count.
#   toolchain  the pinned rust toolchain (tests/rust.sh --toolchain-ready, prepush_hook.bats).
# Read by tests.yml's picks step (what fail-before's job loads) and by ci_gate.bats' lint (a NOTES_BIN step
# runs every notes file). Why one home: the lint read only the file itself, so the split inbox-triage
# files, guarded by their common.bash, ran in no job and a removed verb stayed green (ar-11167).
case "${1:-}" in
  notes) guard='^ *\[ -n "\$\{NOTES_BIN:-\}" \] \|\| skip "NOTES_BIN' ;;
  toolchain) guard='^[^#]*"\$REPO/tests/rust\.sh" --toolchain-ready' ;;
  *) echo "usage: needs.sh notes|toolchain <bats file>" >&2; exit 2 ;;
esac
f=${2:?usage: needs.sh notes|toolchain <bats file>}
files=("$f")
while IFS= read -r h; do files+=("${f%/*}/${h%.bash}.bash"); done \
  < <(sed -nE "s/^ *load +['\"]?([A-Za-z0-9_./-]+).*/\1/p" "$f" 2>/dev/null)
grep -qsE "$guard" "${files[@]}"
