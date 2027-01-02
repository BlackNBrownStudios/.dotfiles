#!/usr/bin/env bats
# store-sync, the staging of a commit (store_sync/stage.rs): the add's retries and the nested checkouts it keeps out.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# add_shim <fails>: a git on PATH whose first <fails> `add` calls die as a file vanishing mid-walk does.
add_shim() {
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  cat > "$SANDBOX/shim/git" <<SH
#!/bin/bash
for a in "\$@"; do
  if [ "\$a" = add ]; then
    n=\$(cat "$SANDBOX/adds" 2>/dev/null || echo 0)
    echo \$((n + 1)) > "$SANDBOX/adds"
    if [ "\$n" -lt "$1" ]; then echo "fatal: unable to stat 'queue/gone.md': No such file or directory" >&2; exit 128; fi
    break
  fi
done
exec "$real" "\$@"
SH
  chmod +x "$SANDBOX/shim/git"
}

@test "a file that vanishes while git add walks the tree costs a retry, never the unit (ar-4583)" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  add_shim 2
  PATH="$SANDBOX/shim:$PATH" run on a
  assert_success
  assert_equal "$(cat "$SANDBOX/adds")" 3
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "a git add that keeps failing still fails the unit with 3 (ar-4583)" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  add_shim 99
  PATH="$SANDBOX/shim:$PATH" run on a
  assert_failure 3
  assert_output --partial "ERROR: could not commit ."
  assert_equal "$(cat "$SANDBOX/adds")" 3
  # sync.log says why, in git's words: a held lock and a full disk read differently.
  assert_equal "$(grep -cF "ERROR: staging failed: fatal: unable to stat 'queue/gone.md'" "$SANDBOX/a/.sync/sync.log")" 1
}

@test "a nested checkout under the store (a .git gitfile) is never committed as a gitlink (ar-13009)" {
  peer a
  local src="$SANDBOX/src"
  git init -q -b master "$src"
  git -C "$src" commit -q --allow-empty -m src
  # One a past sync committed, as a checkout made while the add walks would be.
  git -C "$src" worktree add -q "$SANDBOX/a/plans/old"
  git -C "$SANDBOX/a" add plans/old 2>/dev/null
  git -C "$SANDBOX/a" commit -q -m 'a past sync'
  grep -q '^160000' <<<"$(git -C "$SANDBOX/a" ls-files -s plans/old)" || fail "the fixture committed no gitlink"
  git -C "$src" worktree add -q "$SANDBOX/a/plans/wt"
  [ -f "$SANDBOX/a/plans/wt/.git" ] || fail "the fixture is not a gitfile checkout"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_success
  assert_output --partial "COMPLETE"
  assert_output --partial "plans/wt is a nested git checkout, left out of the store"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  [ -z "$(git -C "$ORIGIN" ls-tree -r master | awk '$1 == "160000"')" ] || fail "a gitlink reached origin: $(git -C "$ORIGIN" ls-tree -r master)"
  assert_output --partial "plans/old is a nested git checkout, left out of the store"
  [ -f "$SANDBOX/a/plans/old/.git" ] || fail "the sync removed the checkout itself"
  git -C "$src" worktree remove --force "$SANDBOX/a/plans/old"
  assert_equal "$(git -C "$SANDBOX/a" status --porcelain -uall)" "?? plans/wt/"
  # The checkout is no change: a write hook's sync finds the store clean and does nothing.
  local log; log=$(cat "$SANDBOX/a/.sync/sync.log")
  STORE_SYNC_FG=1 run on a --now --bg
  assert_success
  assert_equal "$(cat "$SANDBOX/a/.sync/sync.log")" "$log"
  # Once the checkout is gone, real files at its path sync: nothing of the guard outlives it.
  git -C "$src" worktree remove --force "$SANDBOX/a/plans/wt"
  mkdir -p "$SANDBOX/a/plans/wt"
  echo 'a plan' > "$SANDBOX/a/plans/wt/p.md"
  run on a
  assert_success
  refute_output --partial "nested git checkout"
  assert_equal "$(show "$ORIGIN" plans/wt/p.md)" "a plan"
}
