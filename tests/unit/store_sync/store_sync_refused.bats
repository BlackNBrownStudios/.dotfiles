#!/usr/bin/env bats
# store-sync, a merge git refuses: counted per remote, paged at the second sync in a row with the file named, reset by a clean merge.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# refused_ff <machine>: a git whose fast-forward finds queue/item.md edited under it, as a write that lands mid-sync
# does; the edit is gone again after, so each round meets the same refusal and never a conflict. With CUT set, the sync
# gets a TERM as it merges.
refused_ff() {
  local real f="$SANDBOX/$1/queue/item.md"; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  cat > "$SANDBOX/shim/git" <<SH
#!/usr/bin/env bash
case " \$* " in *" --ff-only "*) ;; *) exec "$real" "\$@" ;; esac
cp "$f" "$SANDBOX/item.was"
echo 'mid-sync edit' > "$f"
[ -z "\${CUT:-}" ] || kill -TERM "\$PPID"
"$real" "\$@"; rc=\$?
cp "$SANDBOX/item.was" "$f"
exit \$rc
SH
  chmod +x "$SANDBOX/shim/git"
}

@test "a merge refused in two syncs in a row pages once with the file named, and a clean merge resets the count (ar-13549)" {
  peer a; peer b
  echo 'state: queued' > "$SANDBOX/a/queue/item.md"; on a >/dev/null; on b >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"; on a >/dev/null
  echo 'mine' > "$SANDBOX/b/lessons/b.md"
  refused_ff b
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_output --partial "would be overwritten by merge: queue/item.md"
  assert_equal "$(pages)" 0
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_equal "$(pages)" 1
  run grep '^agent-notify' "$NOTES_FIXTURE/calls.log"
  assert_output --regexp 'could not merge origin in 2 syncs in a row.*queue/item\.md'
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_equal "$(pages)" 1
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  run on b
  assert_success
  assert_equal "$(cat "$SANDBOX/b/queue/item.md")" 'state: done'
  assert_equal "$(show "$ORIGIN" lessons/b.md)" mine
  [ ! -e "$SANDBOX/b/.sync/merge-refused-origin" ]
  assert_equal "$(pages)" 1
  # Merged by hand since: a --now sync with nothing to do resets the count too.
  echo 1 > "$SANDBOX/b/.sync/merge-refused-origin"
  run on b --now
  assert_success
  [ ! -e "$SANDBOX/b/.sync/merge-refused-origin" ]
}

@test "a refused fast-forward with no local commit names its file too, and a sync a TERM cut short is not counted (ar-13549)" {
  peer a; peer b
  echo 'state: queued' > "$SANDBOX/a/queue/item.md"; on a >/dev/null; on b >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"; on a >/dev/null
  refused_ff b
  CUT=1 PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure 143
  [ ! -e "$SANDBOX/b/.sync/merge-refused-origin" ]
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_output --partial "would be overwritten by merge: queue/item.md"
  assert_equal "$(cat "$SANDBOX/b/.sync/merge-refused-origin")" 1
  assert_equal "$(pages)" 0
}
