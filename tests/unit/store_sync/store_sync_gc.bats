#!/usr/bin/env bats
# store-sync gc (ar-12237): git's auto gc ran detached in whatever unit a commit or fetch in the store came
# from, sentinel's included, so store-gc.timer's pass turns it off in the clone and runs gc in its own unit.

load 'common'

@test "store-sync gc turns auto gc off, so a write's sync packs nothing, and runs gc itself, expiring no reflog (ar-12237)" {
  peer a
  local reflog="$SANDBOX/a/.git/logs/HEAD" old i
  old=$(head -1 "$reflog" | sed -E 's/> [0-9]+ ([+-][0-9]{4})/> 1700000000 \1/')
  for _ in $(seq 150); do printf '%s\n' "$old"; done > "$reflog"
  mkdir -p "$SANDBOX/blobs"
  for i in $(seq 3000); do echo "$i" > "$SANDBOX/blobs/$i"; done
  ls -d "$SANDBOX"/blobs/* | git -C "$SANDBOX/a" hash-object -w --stdin-paths > /dev/null
  export STORE_SYNC_GC_AUTO=1
  run on a gc
  assert_success
  assert_equal "$(git -C "$SANDBOX/a" config gc.auto)" 0
  assert_equal "$(git -C "$SANDBOX/a" config maintenance.auto)" false
  [ -n "$(find "$SANDBOX/a/.git/objects/pack" -name '*.pack' -newer "$reflog")" ] || fail "gc wrote no pack, so it did not run"
  assert_equal "$(grep -c '> 1700000000 ' "$reflog")" 150
  # Past git's default threshold (gc --auto samples objects/17), with auto gc in the foreground: a write's
  # sync now starts none, so the pack count holds.
  mkdir -p "$SANDBOX/more"
  for i in $(seq 3001 9000); do echo "$i" > "$SANDBOX/more/$i"; done
  ls -d "$SANDBOX"/more/* | git -C "$SANDBOX/a" hash-object -w --stdin-paths > /dev/null
  unset STORE_SYNC_GC_AUTO
  local packs; packs=$(git -C "$SANDBOX/a" count-objects -v | sed -n 's/^packs: //p')
  export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=maintenance.autoDetach GIT_CONFIG_VALUE_0=false \
    GIT_CONFIG_KEY_1=gc.autoDetach GIT_CONFIG_VALUE_1=false
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_equal "$(git -C "$SANDBOX/a" count-objects -v | sed -n 's/^packs: //p')" "$packs"
}

@test "store-sync gc bounds the threads and window memory of the pack-objects it starts (ar-13296)" {
  peer a
  mkdir -p "$SANDBOX/blobs"
  local i; for i in $(seq 600); do echo "$i" > "$SANDBOX/blobs/$i"; done
  ls -d "$SANDBOX"/blobs/* | git -C "$SANDBOX/a" hash-object -w --stdin-paths > /dev/null
  export STORE_SYNC_GC_AUTO=1 GIT_TRACE2_EVENT="$SANDBOX/trace" GIT_TRACE2_CONFIG_PARAMS=pack.threads,pack.windowmemory
  run on a gc
  assert_success
  # The config pack-objects itself read, not the words on store-sync's command line.
  local sid; sid=$(jq -rn 'first(inputs | select(.event == "start" and (.argv | index("pack-objects"))) | .sid)' "$SANDBOX/trace")
  [ -n "$sid" ] || fail "gc started no pack-objects"
  run jq -r --arg sid "$sid" 'select(.event == "def_param" and .sid == $sid) | "\(.param | ascii_downcase)=\(.value)"' "$SANDBOX/trace"
  assert_line "pack.threads=2"
  assert_line "pack.windowmemory=256m"
  # The backstop: a gc that outgrows its bounds is killed alone, not with a neighbour in the user slice.
  run grep -cxF 'MemoryMax=3G' "$REPO_ROOT/.config/systemd/user/store-gc.service"
  assert_output 1
}
