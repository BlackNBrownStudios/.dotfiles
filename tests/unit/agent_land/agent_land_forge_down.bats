#!/usr/bin/env bats
# agent-land: a public dotfiles landing while the private forge is down (ar-9975). split_gate's Forgejo search and
# pair_branch_gate's ls-remote and branch-PR read fall back, while the forgejo hold stands, to the last snapshot: the PR
# store (schedules-sync prs --stale-ok) and the private checkout's cached origin heads. gh, git, curl and schedules-sync
# are stubbed (common.bash); agent-hold is the real one.
# shard-seconds: 6 (three landings' worth of the sibling split-gate cases)

load 'common'

STORE=forgejo.example/me/.dotfiles-private

# forge_down: a public landing of org/.dotfiles#42 whose private pair's forge answers nothing: its PR search fails for every
# owner and the pair checkout's ls-remote fails. The pair's last fetch cached its main and ship-priv. No hold yet.
forge_down() {
  forgejo
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url.of.priv"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  touch "$NOTES_FIXTURE/fj.search.fail" "$NOTES_FIXTURE/remote.fail.of.priv"
  printf 'aaaa\trefs/heads/main\nbbbb\trefs/heads/ship-priv\n' >"$NOTES_FIXTURE/cached.of.priv"
}

# hold_forgejo: the fleet's word that the private forge is down.
hold_forgejo() { "$REPO_ROOT/.local/bin/agent-hold" set forgejo --kind resource --by ar-9017 "the private forge answers 403"; }

# snapshot JSON: the PR store's open PRs by repo, as `prs all --state open --stale-ok --by-repo` prints them.
snapshot() { ss_answer prs.all.out "$1"; }

@test "the private forge down, both split gates read the last snapshot and the public landing completes (ar-9975)" {
  # NEGATIVE CONTROL: before ar-9975 the Forgejo search and the pair's ls-remote failing refused every full public
  # dotfiles landing "nothing touched; re-run" until the private forge answered (2026-12-12 to 12-14, ar-9726).
  forge_down
  snapshot '{}'
  # with no forgejo hold the failed read may be this machine's (a token, its network): refused as before, no snapshot read
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: '
  run grep -c '^schedules-sync prs all' "$LOG"
  assert_output 0
  hold_forgejo
  : >"$LOG"
  # 1. the snapshot holds an open private PR naming ship: the split gate refuses from it, as from the live search
  snapshot '{"'$STORE'":[{"forge":"forgejo","repo":"'$STORE'","number":332,"state":"OPEN","branch":"ship-priv","items":["ship"]}],"org/.dotfiles":[{"forge":"github","repo":"org/.dotfiles","number":42,"state":"OPEN","items":["ship"]}]}'
  ss_answer "prs.${STORE//\//_}.out" '[]'
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "read me's open Forgejo PRs from the PR store's last snapshot instead"
  assert_output --partial 'me/.dotfiles-private#332 is open and names ship, which a full landing would close'
  run grep -c '^schedules-sync prs all --state open --stale-ok --by-repo$' "$LOG"
  refute_output 0
  # 2. that PR is gone from the snapshot, and the cached ship-priv has no PR in it: the branch gate refuses
  snapshot '{"'$STORE'":[{"forge":"forgejo","repo":"'$STORE'","number":560,"state":"OPEN","branch":"x","items":["other"]}]}'
  : >"$LOG"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "so the gate reads its cached origin heads"
  assert_output --partial "priv has ship-priv pushed with no PR"
  run grep -c "^schedules-sync prs $STORE --state all --branch ship-priv --stale-ok\$" "$LOG"
  assert_output 1
  # the forge was never asked for the branch's PRs once its listing failed
  run grep -c 'pulls?state=all' "$LOG"
  assert_output 0
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  # 3. the store's snapshot, 2h old, holds ship-priv's merged PR: the private half landed, so the landing completes
  ss_answer "prs.${STORE//\//_}.out" '[{"forge":"forgejo","repo":"'$STORE'","number":332,"state":"MERGED","branch":"ship-priv","head_sha":"bbbb"}]'
  ss_answer "prs.${STORE//\//_}.err" "$STORE: PRs last synced 2026-12-18T10:00:00Z, older than 30m, read as last synced (--stale-ok)"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'older than 30m, read as last synced (--stale-ok)'
  assert_line 'item: ship done with pr:org/.dotfiles#42'
}

@test "the private forge down with no snapshot to stand in refuses as before, nothing touched (ar-9975)" {
  forge_down
  hold_forgejo
  # the store has no answer: the search refuses under the hold, naming the forge's failure and why the store cannot stand in
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'the search for open PRs naming ship failed while forgejo since'
  assert_output --partial '(Forgejo issues/search on forgejo.example: '
  assert_output --partial 'the PR store cannot stand in for it: schedules-sync prs exited 0 with no answer), nothing touched'
  # one of the private owner's repos has no store file: refused too
  snapshot '{}'
  ss_answer prs.all.rc 1
  ss_answer prs.all.err "$STORE: no PR store at /x"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "the PR store cannot stand in for it: $STORE: no PR store at /x"
  # the search stands in, but the pair checkout never fetched: the branch gate refuses
  rm "$NOTES_FIXTURE/ss.prs.all.rc" "$NOTES_FIXTURE/ss.prs.all.err" "$NOTES_FIXTURE/cached.of.priv"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "listing the branches of $BATS_TEST_TMPDIR/priv failed while forgejo since"
  assert_output --partial "($BATS_TEST_TMPDIR/priv has no cached origin heads), nothing touched"
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}
