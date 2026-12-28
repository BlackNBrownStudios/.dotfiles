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

@test "a --partial landing whose proof fails after the merge keeps the partial marker (ar-2904)" {
  touch "$NOTES_FIXTURE/not.ancestor"
  run "$LAND" 42 --item ship --partial
  assert_failure 1
  assert_output --partial 'proof failed: merge_proof: REFUSING'
  run agent-queue show ship --json
  assert_equal "$(jq -r '.partial // ""' <<<"$output")" yes
}

@test "a merge commit not on origin/<base> is refused: the item stays open and no row closes" {
  item fix 'board:game:fix it' human
  touch "$NOTES_FIXTURE/not.ancestor"
  run "$LAND" 42 --item fix
  assert_failure 1
  assert_output --partial 'proof failed: merge_proof: REFUSING'
  run grep -- '--action land-failed' "$LOG"
  assert_output --partial '--why merged, but proof: merge_proof: REFUSING'
  run grep -c '^notes' <(not_recorded)
  assert_output 0
  run agent-queue show fix --json
  assert_equal "$(jq -r '"\(.state) \(.merged // "-")"' <<<"$output")" 'running -'
}

@test "the item records the proven merge commit" {
  CLAUDE_CODE_SESSION_ID=sid-m run "$LAND" 42 --item ship
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.merged)"' <<<"$output")" 'done fedcba9876543210fedcba9876543210fedcba98'
}

@test "no queue item: refused before any gh or git call, naming how to add one" {
  rm "$AGENT_QUEUE_DIR"/running/*-ship.md
  run "$LAND" 42
  assert_failure 2
  assert_output --partial 'no queue item for this session: agent-queue add --running'
  run cat "$LOG"
  assert_output ''
}

@test "--project and --title are gone: the item is the record" {
  run "$LAND" 42 --project dotfiles --title "ship it"
  assert_failure 2
  assert_output --partial '--project is gone'
  run cat "$LOG"
  assert_output ''
}

@test "--sheet is gone" {
  run "$LAND" 42 --item ship --sheet
  assert_failure 2
  assert_output --partial 'unknown flag: --sheet'
}

@test "the PR's changed files credit the item to the game whose path owns the most" {
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/map.json"
  jq -n '{paths: {"/x/game": "game"}, trackers: {"arena": {repo: "game", path: "Assets/Arena"},
    "level": {repo: "game", path: "Assets/Level"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  item played
  sed -i 's/^project: dotfiles$/project: game/' "$AGENT_QUEUE_DIR/running/20261103-100000-played.md"
  printf '%s\n' Assets/Arena/A.cs Assets/Arena/B.cs Assets/Level/L.cs Assets/Shared/S.cs >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item played
  assert_success
  assert_line 'item: played done with pr:o/r#42, credited to arena (touches arena level)'
  run agent-queue show played --json
  assert_equal "$(jq -r '"\(.state) \(.project) \(.touches)"' <<<"$output")" 'done arena arena level'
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

@test "a diff too big for GitHub to list is read from git (playground #3231)" {
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/map.json"
  jq -n '{paths: {"/x/game": "game"}, trackers: {"arena": {repo: "game", path: "Assets/Arena"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  item huge
  sed -i 's/^project: dotfiles$/project: game/' "$AGENT_QUEUE_DIR/running/20261103-100000-huge.md"
  touch "$NOTES_FIXTURE/files.toobig"
  printf 'M\tAssets/Arena/Big.unity\nR087\tdocs/old.md\tdocs/new.md\n' >"$NOTES_FIXTURE/diff.status"
  run "$LAND" 42 --item huge
  assert_success
  assert_line 'item: huge done with pr:o/r#42, credited to arena (touches arena)'
  assert_line 'landed #42'
  run grep -c '^git -C [^ ]* fetch -q origin 5eedbase5eedbase 0123456789abcdef$' "$LOG"
  assert_output 2  # workflow gate, then validate gate after the catch-up
  run grep -c '^git -C [^ ]* diff --name-status -M 5eedbase5eedbase...0123456789abcdef$' "$LOG"
  assert_output 2
}

@test "files that cannot be read leave the item's project and never fail the landing" {
  item unread
  touch "$NOTES_FIXTURE/files.fail"
  # Already merged: on an open PR unreadable files refuse the merge (validate gate, its own case).
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item unread
  assert_success
  assert_line 'item: unread done with pr:o/r#42, not credited (gh api: HTTP 502)'
  assert_line 'landed #42'
  run agent-queue show unread --json
  assert_equal "$(jq -r '"\(.state) \(.project)"' <<<"$output")" 'done dotfiles'
}

@test "a file list past a pipe's buffer with no project map credits nothing and is no failure (#6372 CI)" {
  # attribute exits 0 unread when the map is no file; piped to it under pipefail, the writer's
  # SIGPIPE read as "not credited ()", a race only a busy runner lost. 5000 paths always lose it.
  item wide
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/no-map.json"
  seq -f 'docs/wide/file-%05g.md' 5000 >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item wide
  assert_success
  assert_line 'item: wide done with pr:o/r#42'
  refute_output --partial 'not credited'
}

@test "an attribute that fails with no output names its exit code, and the landing still lands (ar-10711)" {
  item mute
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the landing calls the queue in process (kept.rs)
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
[ "\$1" = attribute ] && exit 3
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$LAND" 42 --item mute
  assert_success
  assert_line 'item: mute done with pr:o/r#42, not credited (agent-queue attribute exited 3 with no output)'
  assert_line 'landed #42'
}

@test "a lock timeout on the item step is retried: the item still gets the PR and moves to done" {
  item tidy-loader
  lock_busy set 2
  run "$LAND" 42 --item tidy-loader
  assert_success
  assert_output --partial 'item: tidy-loader done with pr:o/r#42'
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.pr)"' <<<"$output")" 'done o/r#42'
}

@test "a warning agent-queue show prints on stderr stays out of the item JSON: the landing still closes the item" {
  item tidy-loader
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the landing calls the queue in process (kept.rs)
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
[ "\$1" = show ] && echo "agent-queue: tidy-loader: a phase line it was filed for is gone from plan.md" >&2
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$LAND" 42 --item tidy-loader
  assert_success
  refute_output --partial 'parse error'
  assert_output --partial 'item: tidy-loader done with pr:o/r#42'
}

@test "a warning the move to done prints is said on the landing, which still closes the item (ar-10954)" {
  item tidy-loader
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the landing calls the queue in process (kept.rs)
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
[ "\$1 \$3" = "move done" ] && echo "agent-queue: tidy-loader: proves_at not set" >&2
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line 'agent-queue: tidy-loader: proves_at not set'
  refute_line 'tidy-loader: running -> done'
  assert_line 'item: tidy-loader done with pr:o/r#42'
}

@test "a lock that stays busy past every try fails the item step, naming the lock" {
  item tidy-loader
  lock_busy set 9
  AGENT_LAND_QUEUE_TRIES=3 run "$LAND" 42 --item tidy-loader
  assert_failure 1
  assert_output --partial 'item failed: agent-queue: the queue is locked by another writer'
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r .state <<<"$output")" running
}

@test "a busy lock on the move to done after the merge names the re-run, and the re-run closes the item (ar-3089)" {
  item tidy-loader
  lock_busy move 9
  AGENT_LAND_QUEUE_TRIES=3 run "$LAND" 42 --item tidy-loader
  assert_failure 1
  assert_output --partial 'item failed: agent-queue: the queue is locked by another writer; #42 is merged and only its record is left: re-run agent-land 42 --item tidy-loader to finish it'
  run grep -c -- '--why merged, but item: .*only its record is left' "$LOG"
  assert_output 1
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.closing_pr)"' <<<"$output")" 'running o/r#42'
  echo 0 >"$SANDBOX/busy.n"
  run "$LAND" 42 --item tidy-loader
  assert_success
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r .state <<<"$output")" done
}

@test "a failure before the merge names no re-run of a merged PR (negative control)" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item ship
  assert_failure 1
  refute_output --partial 'only its record is left'
}

@test "a lock timeout on the pre-merge item read is retried" {
  item tidy-loader
  lock_busy show 2
  run "$LAND" 42 --item tidy-loader
  assert_success
  assert_output --partial 'item: tidy-loader done with pr:o/r#42'
}

@test "a pre-merge item read whose lock never clears says so, and nothing merges" {
  item second
  lock_busy show 9
  run "$LAND" 42 --item second
  assert_failure 2
  assert_output --partial 'the queue is locked by another writer: nothing merged'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "agent-land gates nothing on after:: the queue holds a live after: before the item starts, so a landing merges and clears open_pr (ar-10427)" {
  item base
  item tidy-loader
  agent-queue set tidy-loader after=base
  CLAUDE_CODE_SESSION_ID=sid-l run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'is stacked on'
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr) \(.open_pr // "")"' <<<"$output")" 'done ok o/r#42 '
}

@test "a --partial landing hands open_pr: back to the item's other open PR (ar-3852, ar-9167)" {
  item tidy-loader
  agent-queue set tidy-loader open_pr=o/r#9
  run "$LAND" 42 --item tidy-loader --partial
  assert_success
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '.open_pr // "gone"' <<<"$output")" 'o/r#9'
}

# ar-11430: each re-run on .dotfiles#6782 dropped .dotfiles-private#658 from ar-11107's open_pr: (2026-12-22).
@test "re-running agent-land on the first of an item's two PRs keeps the second in open_pr:, until its forge reads it done (ar-11430)" {
  # NEGATIVE CONTROL: record_open wrote open_pr: whole, so a run that ended on red checks left o/r#42 alone there.
  local open_pr='agent-queue show tidy-loader --json | jq -r .open_pr'
  item tidy-loader
  agent-queue set tidy-loader 'open_pr=o/r#42 o/p#9'
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item tidy-loader --partial
  assert_failure
  assert_output --partial 'checks failed: Checks'
  assert_equal "$(eval "$open_pr")" 'o/r#42 o/p#9'
  # Recorded second first, this PR still leads: a reader of one ref takes the one this run is on.
  agent-queue set tidy-loader 'open_pr=o/p#9'
  run "$LAND" 42 --item tidy-loader --partial
  assert_equal "$(eval "$open_pr")" 'o/r#42 o/p#9'
  # A forge that does not answer drops nothing; one that reads it closed does.
  echo 'not json' >"$NOTES_FIXTURE/prior.json"
  run "$LAND" 42 --item tidy-loader --partial
  assert_equal "$(eval "$open_pr")" 'o/r#42 o/p#9'
  echo '{"state":"CLOSED","mergeCommit":null}' >"$NOTES_FIXTURE/prior.json"
  run "$LAND" 42 --item tidy-loader --partial
  assert_equal "$(eval "$open_pr")" 'o/r#42'
}

@test "a --partial landing that failed once still hands open_pr: to the item's second PR on its re-run (ar-11430)" {
  # NEGATIVE CONTROL: the second PR lived only in the first run's memory (prior_open), so the re-run cleared open_pr:.
  item tidy-loader
  agent-queue set tidy-loader open_pr=o/p#9
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item tidy-loader --partial
  assert_failure
  rm "$NOTES_FIXTURE/checks.out"
  run "$LAND" 42 --item tidy-loader --partial
  assert_success
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.pr) \(.open_pr)"' <<<"$output")" 'running o/r#42 o/p#9'
}

@test "a --partial landing of the PR open_pr: names clears it, so the item never parks on a merged PR (ar-9167)" {
  item tidy-loader
  agent-queue set tidy-loader open_pr=o/r#42
  run "$LAND" 42 --item tidy-loader --partial
  assert_success
  assert_line --partial 'item: tidy-loader partial with pr:o/r#42'
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.partial) \(.pr) \(.open_pr // "" | if . == "" then "gone" else . end)"' <<<"$output")" 'running yes o/r#42 gone'
}

@test "a partial landing on an item another session owns records the PR without claiming the item (ar-3368)" {
  item ship
  agent-queue claim ship --sid sid-owner >/dev/null
  run agent-queue show ship --json
  assert_equal "$(jq -r .sessions <<<"$output")" 'sid-owner'

  # A partial landing from a different session records the PR but does not claim the item.
  CLAUDE_CODE_SESSION_ID=sid-lander run "$LAND" 42 --item ship --partial
  assert_success
  assert_line --partial 'item: ship partial with pr:o/r#42'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .sessions] | join("|")' <<<"$output")" 'running|yes|o/r#42|sid-owner'
  # It still landed #42, so landed_by names it (ar-2779).
  assert_equal "$(jq -r .landed_by <<<"$output")" 'sid-lander=o/r#42'

  # The final landing from the same non-worker session leaves sessions: alone too (ar-8585); landed_by still names it.
  echo '{"state":"MERGED","mergeCommit":{"oid":"abcdef0123456789abcdef0123456789abcdef01"}}' >"$NOTES_FIXTURE/prior.json"
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  CLAUDE_CODE_SESSION_ID=sid-lander run "$LAND" 43 --item ship
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .sessions, .landed_by] | join("|")' <<<"$output")" 'done|sid-owner|sid-lander=o/r#42 sid-lander=o/p#43'
}

@test "a hand land from a non-worker session leaves the item's sessions: unchanged, the worker's own land records it (ar-8585)" {
  item handed
  agent-queue claim handed --sid sid-worker >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-coord run "$LAND" 42 --item handed
  assert_success
  run agent-queue show handed --json
  assert_equal "$(jq -r '[.state, .sessions, .landed_by] | join("|")' <<<"$output")" 'done|sid-worker|sid-coord=o/r#42'

  # Negative control: the item's own worker (AGENT_QUEUE_ITEM names it) is recorded.
  item mine
  agent-queue claim mine --sid sid-old >/dev/null
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  AGENT_QUEUE_ITEM=mine CLAUDE_CODE_SESSION_ID=sid-new run "$LAND" 43 --item mine
  assert_success
  run agent-queue show mine --json
  assert_equal "$(jq -r .sessions <<<"$output")" 'sid-old sid-new'
}

@test "a partial landing on an item owned via tmux session does not claim the item (ar-3368)" {
  printf 'dotfiles-agent-9\n' >"$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/default,123,0"
  item foreign
  agent-queue set foreign session=lab:foreign-sess >/dev/null
  agent-queue claim foreign --sid sid-old >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-lander run "$LAND" 42 --item foreign --partial
  assert_success
  assert_line --partial 'item: foreign partial with pr:o/r#42'
  run agent-queue show foreign --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .sessions] | join("|")' <<<"$output")" 'running|yes|o/r#42|sid-old'
}

@test "a partial landing from the item's own tmux session under a new id claims it, as does one with no tmux to compare (ar-3368)" {
  printf 'dotfiles-agent-9\n' >"$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/default,123,0"
  item resumed
  agent-queue set resumed session=default:dotfiles-agent-9 >/dev/null
  agent-queue claim resumed --sid sid-old >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-new run "$LAND" 42 --item resumed --partial
  assert_success
  run agent-queue show resumed --json
  assert_equal "$(jq -r .sessions <<<"$output")" 'sid-old sid-new'

  unset TMUX
  item headless
  agent-queue set headless session=lab:somewhere >/dev/null
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  CLAUDE_CODE_SESSION_ID=sid-new run "$LAND" 43 --item headless --partial
  assert_success
  run agent-queue show headless --json
  assert_equal "$(jq -r .sessions <<<"$output")" 'sid-new'
}
