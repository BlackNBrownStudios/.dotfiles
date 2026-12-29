#!/usr/bin/env bats
# agent-land: which item a PR lands on: the session item, --item, --supersedes, --repo, the merge proof, attribution and partial ownership.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# These two stay in bats: own_item's repo check reads the project map through project_map::map_path, a process-wide
# variable (PROJECT_MAP_FILE) a scripted test cannot set for its own thread. The rest of the named-item cases are
# land/run/item/named.rs.
@test "an item taken from the session refuses a PR in another repo, before anything is touched" {
  repo_map
  ITEM_PROJECT=level item store 'board:level:store page' agent
  AGENT_QUEUE_ITEM=store run "$LAND" 42
  assert_failure 2
  assert_output --partial '#42 is in o/r (tools), and store, taken from $AGENT_QUEUE_ITEM, is a level item in game'
  assert_output --partial 'Pass --item store if this PR is that item'
  run grep -c 'pr edit\|pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
  run agent-queue show store --json
  assert_equal "$(jq -r '.state + " " + (.pr // "")' <<<"$output")" 'running '
}

@test "the same PR lands on that item when --item names it, and an item in the PR's repo needs no --item" {
  repo_map
  ITEM_PROJECT=level item store 'board:level:store page' agent
  AGENT_QUEUE_ITEM=other run "$LAND" 42 --item store
  assert_success
  assert_output --partial 'item: store done with pr:o/r#42'
  ITEM_PROJECT=tools item tool 'board:tools:tool fix' agent
  printf 'https://github.com/o/r/pull/43\n' >"$NOTES_FIXTURE/url"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  # #43 is another PR, with its own body: #42's carries "Item: store" now.
  printf 'The change and why.\n\nItem: tool\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=tool run "$LAND" 43
  assert_success
  assert_output --partial 'item: tool done with pr:o/r#43'
}

@test "--supersedes: another session's merged PR lands the item whose own PR it replaced, which leaves pr: (bk-3)" {
  # 2026-11-11 unity-core-playground agent-17 closed #2271 for agent-5's merged #2276, whose body named agent-5's item.
  item other 'board:dotfiles:the other item'
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'The change.\nItem: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'If #42 replaced ship'"'"'s own PR and you closed that one: --supersedes <its number>'
  run "$LAND" 42 --item ship --supersedes 41
  assert_success
  assert_line 'supersedes: #41 closed, replaced by #42'
  assert_line 'landed #42'
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr)"' <<<"$output")" 'done ok o/r#42'
  run grep -c 'pr edit' "$LOG"
  assert_output 0
  # an item that records its closed PR (a --pr-only run) drops it, so settle_prior does not refuse it
  item ship2 'board:dotfiles:ship it too' agent
  agent-queue set ship2 pr=o/r#41 >/dev/null
  printf '{"state":"CLOSED","headRefOid":"5eed","body":"no item line","createdAt":"2026-11-11T03:00:00Z"}\n' >"$NOTES_FIXTURE/sup.json"
  # the dry run drops it before the one-PR-per-repo gate too, as the real run does (ar-8808); without --supersedes it refuses
  run "$LAND" 42 --item ship2 --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship2 is open and already carries o/r#41, and an item carries one PR per repo'
  run "$LAND" 42 --item ship2 --supersedes 41 --dry-run
  assert_success
  refute_output --partial 'one PR per repo'
  run "$LAND" 42 --item ship2 --supersedes 41
  assert_success
  run agent-queue show ship2 --json
  assert_equal "$(jq -r '"\(.state) \(.pr) \(.merged | length)"' <<<"$output")" 'done o/r#42 40'
}

@test "--supersedes refuses an open PR to land, and a superseded PR that is open, merged, not the item's or newer than the merge, touching nothing (bk-3)" {
  # NEGATIVE CONTROL: each would record #42 on ship with no tie between them.
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'Item: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  local args
  for args in 'OPEN|Item: ship|#41 in o/r is OPEN, not closed' 'MERGED|Item: ship|#41 merged, so nothing replaced it' \
              'CLOSED|Item: other|nothing ties #41 to ship' 'CLOSED|Item: ship|#42 merged before #41 was opened|2026-11-12T00:00:00Z'; do
    IFS='|' read -r st b want at <<<"$args"
    jq -nc --arg s "$st" --arg b "$b" --arg at "${at:-2026-11-11T03:00:00Z}" '{state: $s, headRefOid: "5eed", body: $b, createdAt: $at}' >"$NOTES_FIXTURE/sup.json"
    run "$LAND" 42 --item ship --supersedes 41
    assert_failure
    assert_output --partial "$want"
  done
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  rm "$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_failure
  assert_output --partial '--supersedes takes a merged PR, and #42 is OPEN'
  run grep -c 'pr merge\|pr edit\|^notes' "$LOG"
  assert_output 0
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.pr // "-")"' <<<"$output")" 'running -'
}

@test "--supersedes reads when the PRs opened and merged under BSD date, which has no -d, offset or not (ar-9207)" {
  # The mac-mini's BSD date has no -d, so supersedes_mine died there: cannot read when #41 opened or #42 merged.
  local real; real=$(command -v date)
  printf '#!/usr/bin/env bash\nfor a; do case $a in -d* | --date*) echo "date: illegal option -- d" >&2; exit 1 ;; esac; done\nexec %q "$@"\n' "$real" >"$SANDBOX/bin/date"
  chmod +x "$SANDBOX/bin/date"
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'Item: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  # NEGATIVE CONTROL: Forgejo's -01:00 puts 08:00 at 09:00Z, after the 08:39Z merge; a parse that drops the offset passes it
  jq -nc '{state: "CLOSED", headRefOid: "5eed", body: "Item: ship", createdAt: "2026-11-11T08:00:00-01:00"}' >"$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_failure
  assert_output --partial '#42 merged before #41 was opened'
  jq -nc '{state: "CLOSED", headRefOid: "5eed", body: "Item: ship", createdAt: "2026-11-11T05:00:00.5+02:00"}' >"$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_success
  assert_line 'supersedes: #41 closed, replaced by #42'
  assert_line 'landed #42'
}

@test "--repo: every gh pr and run call names the repo, and a checkout of another repo is refused before anything is touched" {
  echo https://github.com/o/p/pull/42 >"$NOTES_FIXTURE/url"
  run "$LAND" 42 --repo o/p --item ship
  assert_failure 1
  assert_output --partial 'repo failed: #42 is o/p#42 (--repo), but this checkout'"'"'s origin is o/r: run from a checkout of o/p, or pass --repo o/r for o/r#42'
  run grep -c '^gh pr edit\|^git -C . fetch' "$LOG"
  assert_output 0
  : >"$LOG"
  echo https://github.com/O/P/ >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 42 --repo o/p --item ship
  assert_success
  assert_line 'item: ship done with pr:o/p#42'
  run grep -E '^gh (pr|run) ' "$LOG"
  refute_output --regexp '^gh (pr [a-z]+ 42|run list) (--[a-z]|$)'
  assert_output --partial 'gh pr merge 42 -R o/p --squash'
}

@test "outside a checkout with no repo known, a landing is refused before any gh call or merge (ar-2371)" {
  touch "$NOTES_FIXTURE/no.checkout"
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'is not a usable git checkout (fatal: not a git repository)'
  assert_output --partial 'Run it from a checkout of the PR repo'
  # only the guard's own probe ran: no gh call, no other git call
  run cat "$LOG"
  assert_output 'git rev-parse --show-toplevel'
  # a dry run reads no checkout, so it still prints its steps
  run "$LAND" 42 --repo o/r --item ship --dry-run
  assert_success
}

@test "--repo outside a checkout clones the repo sparse, enters the PR's branch, lands, and removes the clone (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  assert_output --partial "clone: no checkout of o/r here; working from $AGENT_LAND_CLONES/o--r-42 on pr-42"
  assert_line 'landed #42'
  run grep -E '^git (clone|checkout|-C .* sparse-checkout)' "$LOG"
  assert_line --index 0 "git clone -q --filter=blob:none --sparse https://github.com/o/r.git $AGENT_LAND_CLONES/o--r-42"
  assert_line --index 1 "git -C $AGENT_LAND_CLONES/o--r-42 sparse-checkout set .github .agent-land config docs scripts tests"
  assert_line --index 2 'git checkout -q -B pr-42 --track origin/pr-42'
  [ ! -e "$AGENT_LAND_CLONES/o--r-42" ]
}

@test "a re-run reuses the PR's clone, and a fork PR stays on the default branch, saying so (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  mkdir -p "$AGENT_LAND_CLONES/o--r-42/.git"
  printf 'true\n' >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --repo o/r --item ship --dry-run
  assert_success
  run "$LAND" 42 --repo o/r --item ship
  assert_output --partial "working from $AGENT_LAND_CLONES/o--r-42 on its default branch (the PR has no same-repo branch to enter)"
  run grep -c '^git clone' "$LOG"
  assert_output 0
}

@test "a repo the project map puts on Forgejo is not cloned from GitHub (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  export SO_FORGEJO_HOSTS=forgejo.example PROJECT_MAP_FILE="$SANDBOX/map.json"
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"forgejo":"o/r"}}}\n' >"$PROJECT_MAP_FILE"
  run "$LAND" 42 --repo o/r --item ship
  assert_failure 2
  assert_output --partial 'o/r lands on Forgejo, and the project map names no clone of it here, so nothing was read'
  run grep -c '^git clone' "$LOG"
  assert_output 0
}
