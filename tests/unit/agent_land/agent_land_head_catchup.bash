# shellcheck shell=bash
# The setup and helpers agent_land_head_catchup.bats and its parts share, so CI shards can spread the parts (ar-8486).


# no_merge_up: the head landed with no merge of the base and no push (dotfiles#3778 pushed three, ar-7348)
no_merge_up() {
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'merging it up and re-checking'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$\|^git merge -q --no-edit origin/main$' "$LOG"
  assert_output 0
}


# A cancelled check (a newer run replaced it) and the newer run of its workflow, queued on the head
SUPERSEDED='[{"name":"Checks","bucket":"cancel","workflow":"Checks","event":"pull_request","completedAt":"2026-11-27T18:00:00Z","link":"https://github.com/o/r/actions/runs/1/job/2"}]'

QUEUED_RUN='[{"databaseId":3,"status":"queued","conclusion":"","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-27T18:01:00Z","startedAt":""}]'


# foreign_fixture: real git, no stubs. A PR branch cut from main merges a mirror's main (its own root,
# like GitHub's main before the catch-up), then main moves on and the branch merges it up, so the
# catch-up merge sits under a merge-up. HEAD is that merge-up.
foreign_fixture() {
  export PATH="${PATH#"$SANDBOX/bin:"}"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
  local w="$SANDBOX/fwork"
  git init -q --bare -b main "$SANDBOX/f.git"
  git clone -q "$SANDBOX/f.git" "$w" 2>/dev/null
  cd "$w"
  git commit -q --allow-empty -m base && git push -q origin main
  git checkout -q --orphan mirror && git commit -q --allow-empty -m mirror-work
  git checkout -q -b pr origin/main
  git merge -q --no-edit --allow-unrelated-histories mirror
  CATCHUP=$(git rev-parse HEAD)
  git checkout -q main && git commit -q --allow-empty -m moved && git push -q origin main
  git checkout -q pr && git merge -q --no-edit origin/main
}


# land_method: the method foreign_merge picks on this checkout, from the shipped libs.
land_method() {
  . "$REPO_ROOT/.local/lib/origin-repo.sh" # repo_fetch, which agent-land sources through session-outcomes.sh
  . "$REPO_ROOT/.local/src/agent-land/lib/core.sh"
  . "$REPO_ROOT/.local/src/agent-land/lib/gates.sh"
  remote=origin base=main pr=42 method=--squash
  foreign_merge
  echo "method $method"
}


# Turn-taking with another landing in flight on the base (ar-7346): #50 is an open PR whose checks are
# pending. in_flight <answers>: open.seq gets #50 as the first <answers> reads of the open PRs, then none.
IN_FLIGHT='[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"CheckRun","status":"IN_PROGRESS"}]}]'

in_flight() {
  : >"$NOTES_FIXTURE/open.seq"
  for _ in $(seq 1 "$1"); do printf '%s\n' "$IN_FLIGHT" >>"$NOTES_FIXTURE/open.seq"; done
}

# marked <rev>: <rev>'s commit is a merge-up catch_up pushed for a near overlap (LANDING_TRAILER)
marked() { printf '%s\n' 'Merge origin/main into pr-x' '' 'Landing: agent-land' >"$NOTES_FIXTURE/msg.$1"; }

strict_base() { echo '{"required_status_checks":{"strict":true}}' >"$NOTES_FIXTURE/protection.json"; }

# no_turn_wait: nothing waited on another landing
no_turn_wait() {
  refute_output --partial 'lands first'
  run grep -c '^sleep ' "$LOG"
  assert_output 0
}
