#!/usr/bin/env bats
# store-sync, the push rounds: a refused push retried, a push lost to another peer's push, an origin that refuses every push.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 3 (estimated by test share of store_sync_clone.bats)

load 'common'

@test "a rejected push is retried in the next round" {
  peer a
  touch "$R/reject-once"
  printf '#!/bin/sh\n[ ! -e "%s" ] || { rm -f "%s"; echo rejected >&2; exit 1; }\n' "$R/reject-once" "$R/reject-once" > "$ORIGIN/hooks/pre-receive"
  chmod +x "$ORIGIN/hooks/pre-receive"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_output --partial "COMPLETE"
  [ ! -e "$R/reject-once" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

# ar-10911: at 10 pushes a minute from two busy peers, hp-victus lost all three rounds about one sync
# in six and went 51 min with no COMPLETE. A push lost because origin moved is a race, not a refusal.
@test "a push that loses more races than TRIES still lands, as origin moved before each refusal (ar-10911)" {
  peer a
  echo 5 > "$R/races"
  cat > "$ORIGIN/hooks/pre-receive" <<EOF
#!/bin/sh
n=\$(cat "$R/races")
[ "\$n" -gt 0 ] || exit 0
echo \$((n - 1)) > "$R/races"
unset GIT_QUARANTINE_PATH GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
tip=\$(git rev-parse master)
git update-ref refs/heads/master "\$(git commit-tree "\$tip^{tree}" -p "\$tip" -m 'another peer')" "\$tip"
echo 'rejected: another peer pushed first' >&2
exit 1
EOF
  chmod +x "$ORIGIN/hooks/pre-receive"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(cat "$R/races")" 0
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "an origin that refuses every push still leaves the write on backup, and says so" {
  peer a
  printf '#!/bin/sh\necho "read-only key" >&2\nexit 1\n' > "$ORIGIN/hooks/pre-receive"
  chmod +x "$ORIGIN/hooks/pre-receive"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_failure
  assert_output --partial "ERROR: origin did not take"
  assert_output --partial "backup at"
  assert_equal "$(on_snap "$BACKUP" queue/item.md)" "state: done"
}
