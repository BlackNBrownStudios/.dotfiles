#!/usr/bin/env bats
# A part of agent_land_item.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-10230).
# shard-seconds: 91 (the mean per-test JUnit seconds of the moved tests over main runs 50063425057 to 50247754400, plus their mean for the 3 tests no run timed yet; tests/shard.sh reads it until main's table lists this file)

load 'common'

# other_checkout: the cwd is a checkout of o/dot, a GitHub repo, so --repo o/r names another repo (ar-10329)
other_checkout() {
  mkdir -p "$SANDBOX/dot" "$SANDBOX/r"
  cd "$SANDBOX/dot" || return 1
  echo git@github.com:o/dot.git >"$NOTES_FIXTURE/origin.url.of.dot"
  export PROJECT_MAP_FILE="$SANDBOX/map.json"
}

@test "--repo naming a Forgejo repo from another repo's checkout lands from the clone the project map names, never through gh (ar-10329)" {
  forgejo
  other_checkout
  echo https://forgejo.example/o/r.git >"$NOTES_FIXTURE/origin.url.of.r"
  echo "$SANDBOX/r" >"$NOTES_FIXTURE/toplevel.of.r"
  jq -n --arg r "$SANDBOX/r" '{forges: {forgejo: "forgejo.example"}, trackers: {r: {forgejo: "o/r"}}, paths: {($r): "r"}}' >"$PROJECT_MAP_FILE"
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  assert_line "home: this is no checkout of o/r; working from its clone $SANDBOX/r (the project map)"
  assert_line 'landed #42'
  run grep -c '^gh pr ' "$LOG"
  assert_output 0
  run grep -c '^curl POST pulls/42/merge ' "$LOG"
  assert_output 1
}

@test "--repo from another repo's checkout enters the mapped clone, then the worktree on the PR's branch (ar-10329)" {
  other_checkout
  echo 5eed5eed5eed5eed >"$NOTES_FIXTURE/head.of.r"
  printf 'worktree %s\nHEAD 5eed5eed5eed5eed\nbranch refs/heads/main\n\nworktree %s\nHEAD 0123456789abcdef\nbranch refs/heads/pr-42\n' "$SANDBOX/r" "$SANDBOX/r-pr" >"$NOTES_FIXTURE/worktree.list"
  mkdir -p "$SANDBOX/r-pr"
  jq -n --arg r "$SANDBOX/r" '{paths: {($r): "r"}}' >"$PROJECT_MAP_FILE"
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  assert_line "home: this is no checkout of o/r; working from its clone $SANDBOX/r (the project map)"
  assert_line "home: entered $SANDBOX/r-pr, the worktree on pr-42"
  assert_line 'landed #42'
  run grep -c '^gh pr merge 42 -R o/r --squash --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
}

# unheld_branch: from another repo's checkout, a mapped clone of o/r on main and no worktree on the PR's branch
unheld_branch() {
  other_checkout
  echo 5eed5eed5eed5eed >"$NOTES_FIXTURE/head.of.r"
  jq -n --arg r "$SANDBOX/r" '{paths: {($r): "r"}}' >"$PROJECT_MAP_FILE"
}

@test "a PR branch no worktree holds, as a headless land finds one built on another host, lands from a worktree cut at its head, then removed (ar-11102)" {
  unheld_branch
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  assert_line --regexp "^home: cut $HOME/.worktrees/r-land-42-[0-9]+ at the PR head, no worktree holding pr-42$"
  assert_line 'landed #42'
  run grep -cE "^git worktree add -q --detach $HOME/.worktrees/r-land-42-[0-9]+ 0123456789abcdef$" "$LOG"
  assert_output 1
  run grep -c '^gh pr merge 42 -R o/r --squash --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  # The live step's autopull detaches and outlives the run: it gets the clone, never the tree this run removes.
  run grep -c "^dotfiles-autopull --now $SANDBOX/r --bg$" "$LOG"
  assert_output 1
  run find "$HOME/.worktrees" -mindepth 1
  assert_output ''
}

@test "a landing that fails removes the worktree it cut (ar-11102)" {
  unheld_branch
  touch "$NOTES_FIXTURE/merge.fail"
  run "$LAND" 42 --repo o/r --item ship
  assert_failure 1
  assert_output --partial 'home: cut '
  run find "$HOME/.worktrees" -mindepth 1
  assert_output ''
}

@test "--repo naming a Forgejo repo the map gives no clone of refuses from another repo's checkout before any forge read (ar-10329)" {
  forgejo
  other_checkout
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"forgejo":"o/r"}}}\n' >"$PROJECT_MAP_FILE"
  run "$LAND" 42 --repo o/r --item ship
  assert_failure 2
  assert_output --partial "$SANDBOX/dot is not a checkout of o/r; and o/r lands on Forgejo, and the project map names no clone of it here, so nothing was read"
  run grep -c '^gh \|^curl ' "$LOG"
  assert_output 0
}

@test "a clone that fails refuses the landing, saying why, and leaves no clone dir (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout" "$NOTES_FIXTURE/clone.fail"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  run "$LAND" 42 --repo o/r --item ship
  assert_failure 2
  assert_output --partial 'is not a usable git checkout'
  assert_output --partial 'cloning o/r for it failed: fatal: repository not found'
  [ ! -e "$AGENT_LAND_CLONES/o--r-42" ]
  run grep -c '^gh pr \(edit\|checks\|merge\)' "$LOG"
  assert_output 0
}

@test "every git of a landing reads the superproject only: fetch.recurseSubmodules is off, after the caller's own config (ar-8499)" {
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=a.b GIT_CONFIG_VALUE_0=c
  unheld_branch
  mv "$SANDBOX/bin/git" "$SANDBOX/bin/git-stub"
  cat >"$SANDBOX/bin/git" <<EOF
#!/usr/bin/env bash
case "\$*" in 'worktree add '*) env | grep '^GIT_CONFIG_' | sort >"$SANDBOX/config.env" ;; esac
exec "$SANDBOX/bin/git-stub" "\$@"
EOF
  chmod +x "$SANDBOX/bin/git"
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  run cat "$SANDBOX/config.env"
  assert_line GIT_CONFIG_KEY_0=a.b
  assert_line --regexp '^GIT_CONFIG_KEY_[1-9]=fetch.recurseSubmodules$'
  local n=${output%=fetch.recurseSubmodules*}; n=${n##*_}
  assert_line "GIT_CONFIG_VALUE_$n=false"
}

@test "--repo takes <owner>/<repo> only" {
  run "$LAND" 42 --repo o --item ship
  assert_failure 2
  assert_output --partial '--repo takes <owner>/<repo>, not o'
  run cat "$LOG"
  assert_output ''
}

@test "the item's own pr:<owner>/<repo>#N names the repo for a bare number, and makes a MERGED PR its own" {
  item wait1
  agent-queue set wait1 pr=o/p#42 >/dev/null
  agent-queue move wait1 review >/dev/null
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/head.foreign"
  run "$LAND" 42 --item wait1
  assert_success
  assert_line 'item: wait1 done with pr:o/p#42'
  run grep -c '^gh pr view 42 -R o/p ' "$LOG"
  refute_output 0
  # From a checkout of the other repo, the item's ref still wins and the run is refused there.
  item wait2
  agent-queue set wait2 pr=o/p#43 >/dev/null
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/r.git >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 43 --item wait2
  assert_failure 1
  assert_output --partial "#43 is o/p#43 (the item's pr:), but this checkout's origin is o/r"
}

@test "an item recording the number in two repos needs --repo" {
  item two
  agent-queue set two 'pr=o/r#42 o/p#42' >/dev/null
  run "$LAND" 42 --item two
  assert_failure 2
  assert_output --partial 'queue item two records #42 in o/p o/r: pass --repo <owner>/<repo>'
}

@test "a hint gh writes to stderr on success reads into no PR field and no attributed file" {
  # gh 2.105 prints an "event listen" hint on every successful pr view and api call; read with the
  # PR's fields it put "hint:" where the state was and stopped the landing at head (2026-11-19).
  touch "$NOTES_FIXTURE/hint"
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/map.json"
  jq -n '{paths: {"/x/game": "game"}, trackers: {"arena": {repo: "game", path: "Assets/Arena"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  item hinted
  sed -i 's/^project: dotfiles$/project: game/' "$AGENT_QUEUE_DIR/running/20261103-100000-hinted.md"
  printf '%s\n' Assets/Arena/A.cs >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item hinted
  assert_success
  assert_line 'item: hinted done with pr:o/r#42, credited to arena (touches arena)'
  assert_line 'landed #42'
  refute_output --partial 'hint:'
}
