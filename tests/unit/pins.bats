#!/usr/bin/env bats
# What tests/pins.txt must say of the whole tree. A PR that deletes a pinned test, adds one that names a pinned path or
# embeds a new file in notes turns one of these red without touching the pins, so tests/broad.txt runs this file on every
# pull request. Why: they sat in unit/ci_gate.bats, which such a PR did not run, and #8161, #8154 and #8226 failed the
# merge queue on them, each again in every entry stacked behind it (2027-01-01, ar-13002).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/crate_embeds'
}

# A pin that names a path or a test that is gone runs nothing and says nothing, so each must exist (ar-11991).
@test "every tests/pins.txt path and target exists" {
  local path t bad=''
  cd "$BATS_TEST_DIRNAME/../.."
  while read -r path rest; do
    [ -n "$path" ] || continue
    git ls-files --error-unmatch -- "$path" >/dev/null 2>&1 || bad+=" path:$path"
    [ -n "$rest" ] || bad+=" no-target:$path"
    for t in $rest; do
      t=${t#!}
      case $t in
        @notes) ;;
        */) [ -n "$(git ls-files -- "tests/${t}*.bats")" ] || bad+=" dir:$t" ;;
        *) [ -f "tests/$t" ] || bad+=" file:$t" ;;
      esac
    done
  done < <(sed 's/[[:space:]]*#.*//' tests/pins.txt)
  [ -z "$bad" ] || fail "stale pins:$bad"
}

# A new test that names a pinned path (sources a pinned lib, runs a pinned bin) and is not pinned to it would run
# only in the merge queue, as agent_land did for #7249 (ar-11991): every fast-tier file naming a pinned
# path's basename as a word in its code is one of its targets, or a `!` one that only stubs it. A test that reaches it only through a helper is listed by hand.
@test "every fast-tier file that names a pinned path is pinned to it" {
  local path rest t f re missing=''
  cd "$BATS_TEST_DIRNAME/../.."
  while read -r path rest; do
    [ -n "$path" ] || continue
    # A <dir>/ key has no basename to name; its targets are listed by hand. An @notes key is a file the notes
    # binary embeds, pinned for that, not for the tests that name it.
    case $path in */) continue ;; esac
    [ "$rest" != @notes ] || continue
    re="^[^#]*(^|[^A-Za-z0-9._-])$(sed 's/[.]/[.]/g' <<<"${path##*/}")(\$|[^A-Za-z0-9._-])"
    while read -r f; do
      [ -n "$f" ] || continue
      for t in $rest; do
        t=${t#!}
        case "${f#tests/}" in "$t" | "$t"*) continue 2 ;; esac
      done
      missing+=" $path:$f"
    done < <(git grep -lE "$re" -- 'tests/unit/*.bats' 'tests/integ/*.bats')
  done < <(sed 's/[[:space:]]*#.*//' tests/pins.txt)
  [ -z "$missing" ] || fail "fast-tier files that name a pinned path, not in tests/pins.txt:$missing"
}

# notes_pin_misses <pins>: each crate the notes binary links and each file it embeds (crate_embeds) that no
# <pins> key with the @notes target covers, one a line. The shards run only the files a PR picks, so a change to
# one must pick the real-notes cases, as the notes job did by running them on every PR (ar-11786).
notes_pin_misses() {
  local root=$BATS_TEST_DIRNAME/../.. c
  python3 -I - "$1" 3< <(cd "$root" && {
    for c in notes-cli $(sed -n 's/^\([a-z-]*\) *= *{ *path *= *"\.\.\/\([a-z-]*\)".*/\2/p' .local/src/notes-cli/Cargo.toml); do
      echo ".local/src/$c/"
    done
    crate_embeds .local/src/notes-cli
  } | sort -u) <<'PY'
import os, sys
keys = [l.split()[0] for l in open(sys.argv[1]) if l.strip() and not l.startswith("#") and "@notes" in l.split("#")[0].split()[1:]]
for p in os.fdopen(3).read().split():
    if not any(p == k or (k.endswith("/") and p.startswith(k)) for k in keys):
        print(p)
PY
}

@test "every crate notes links and every file it embeds pins the real-notes cases" {
  local pins=$BATS_TEST_DIRNAME/../pins.txt
  run notes_pin_misses "$pins"
  assert_success
  assert_output ''
  # Negative controls: an embedded file's key dropped, and a linked crate's.
  grep -vx '\.local/lib/end-reasons\.conf  @notes' "$pins" >"$BATS_TEST_TMPDIR/file.txt"
  run notes_pin_misses "$BATS_TEST_TMPDIR/file.txt"
  assert_output '.local/lib/end-reasons.conf'
  grep -vx '\.local/src/agent-core/  @notes' "$pins" >"$BATS_TEST_TMPDIR/crate.txt"
  run notes_pin_misses "$BATS_TEST_TMPDIR/crate.txt"
  assert_output --partial '.local/src/agent-core/'$'\n'
}
