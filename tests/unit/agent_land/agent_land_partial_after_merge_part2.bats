#!/usr/bin/env bats
# A part of agent_land_partial_after_merge.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-10230).

load 'common'

@test "an open PR in another repo whose body names the item refuses a full landing before the merge; --partial lands" {
  # NEGATIVE CONTROL: before ar-2665 this merged #42 and closed ship while o/p#43, naming it, was still open,
  # so every item held after: ship started early (ar-2653: .dotfiles#2278 and .dotfiles-private#949, 2026-11-17).
  legacy next "after: ship" --project dotfiles 'next phase'
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"Work.\r\nItem: ship\r\n"},{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/p#43 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#43 with the full flags (agent-land 43 --repo o/p --item ship)'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.pr // ""), (.partial // "")] | join("|")' <<<"$output")" 'running||'
  # --partial is the split's first landing: it does not search, and leaves ship open, holding next.
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
  run grep -c '^gh search prs' "$LOG"
  assert_output 1
  run agent-queue show next --json
  assert_equal "$(jq -r .hold <<<"$output")" 'after ship'
  # A full re-run on #42, merged now, records the same partial and puts #43 on the item, no phase ticked. NEGATIVE CONTROL:
  # before ar-13375 it was refused, so #7992's hourly headless re-run never ended and no session was given private #893.
  echo MERGED >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase '6. agent-land'
  assert_success
  assert_line 'split: #42 is merged and o/p#43 still open for ship: recorded as a partial landing'
  refute_output --partial 'plan: ticked'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .open_pr] | join("|")' <<<"$output")" 'running|yes|o/r#42|o/p#43'
  [ -z "$(board_calls)" ] || fail 'the partial record closed the row'
}

@test "the split search counts only an open PR whose first Item: line is this item, never this PR itself" {
  # A slug that only starts with ship, an Item: line after another, a body with none, and #42 itself.
  printf '%s' '[{"number":7,"repository":{"nameWithOwner":"o/p"},"body":"Item: ship-two"},{"number":8,"repository":{"nameWithOwner":"o/p"},"body":"Item: other\nItem: ship"},{"number":9,"repository":{"nameWithOwner":"o/p"},"body":null},{"number":42,"repository":{"nameWithOwner":"O/R"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "an open Forgejo PR whose body names the item refuses a full GitHub landing; a failed Forgejo search refuses too" {
  # NEGATIVE CONTROL: before ar-646 the split search read GitHub only, so public #4351 closed ar-7141 while
  # Forgejo .dotfiles-private#103, naming it, stayed open; its settings rows never merged and the shepherd
  # exited 1 on every run (2026-12-01).
  forgejo
  printf '%s' '[{"number":103,"repository":{"full_name":"o/p"},"body":"Rows.\r\nItem: ship\r\n"},{"number":7,"repository":{"full_name":"o/p"},"body":"Item: ship-two"}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/p#103 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#103 with the full flags (agent-land 103 --repo o/p --item ship)'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  rm "$NOTES_FIXTURE/fj.search.json"
  touch "$NOTES_FIXTURE/fj.search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: '
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  rm "$NOTES_FIXTURE/fj.search.fail"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "a Forgejo issues/search that times out, on a later page or on the pair's owner, refuses the full landing with a non-zero exit (ar-9877)" {
  # Pins the refusal agent-land 5902 was reported to miss (2026-12-15): no PR names the item here, so a timeout read as an
  # empty list, a later page dropped, or the private owner's search skipped would land and exit 0. Its transcript was not
  # reachable, so this pins the Forgejo paths; the GitHub search's failure is "a failed split search refuses the full landing".
  forgejo
  jq -nc '[range(50) | {number: (. + 100), repository: {full_name: "o/p"}, body: "Item: other"}]' >"$NOTES_FIXTURE/fj.search.json"
  for page in 1 2; do
    echo "page=$page" >"$NOTES_FIXTURE/fj.search.timeout"
    : >"$LOG"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: curl: (28) Operation timed out'
    refute_output --partial 'item: ship done'
    run grep -c "^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=$page\$" "$LOG"
    assert_output 1
    run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
    assert_failure
  done
  # A public dotfiles landing: the PR's own owner answers, the private repo's Forgejo user times out.
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  echo '[]' >"$NOTES_FIXTURE/fj.search.json"
  echo owner=me >"$NOTES_FIXTURE/fj.search.timeout"
  : >"$LOG"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: curl: (28) Operation timed out'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=org&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=me&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a public dotfiles landing also searches the private repo's Forgejo owner, so its open private PR refuses a full landing (ar-8414)" {
  # NEGATIVE CONTROL: before ar-8414 the split search read only the PR's own owner, the public repo's GitHub org,
  # so public #5212 and #5221 closed merry-wondering-gizmo P4 and P6 while private #332 and #333, held by the
  # Forgejo user, were open (2026-12-08).
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":332,"repository":{"full_name":"me/.dotfiles-private"},"body":"Rows.\nItem: ship\n"}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'me/.dotfiles-private#332 is open and names ship, which a full landing would close'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=me&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a private dotfiles landing also searches the public repo's GitHub owner, so its open public PR refuses a full landing (ar-8414)" {
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'org/.dotfiles#5212 is open and names ship, which a full landing would close'
  run grep -c '^gh search prs --owner org ' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a dotfiles landing refuses while the pair repo holds a branch named for the item with no PR, and it lands once the PR exists (ar-8778)" {
  # NEGATIVE CONTROL: before ar-8778 the split search saw only open PRs, so ar-8413 closed on public #5420 while its
  # private half sat pushed on ar-8413-compact-bound with no PR, turning the private queue doc red (2026-12-10).
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  printf 'aaaa\trefs/heads/ship-compact-bound\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'pub has ship-compact-bound pushed with no PR, so ship'"'"'s other half is not open'
  assert_output --partial 'land #42 --partial'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run grep -c '^git -C .*/pub ls-remote --heads origin ship ship-\*$' "$LOG"
  assert_output 1
  # the branch's PR, in any state, is its half: the landing closes the item
  printf '%s' '[{"number":385,"url":"https://github.com/org/.dotfiles/pull/385","state":"MERGED","headRefOid":"aaaa"}]' >"$NOTES_FIXTURE/recent.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:me/.dotfiles-private#42'
}

@test "the unopened-branch gate lets a landing through with no such branch, a partial landing, or another repo (ar-8778)" {
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  # a nested head only tail-matches the pattern: it is no branch of this item
  printf 'bbbb\trefs/heads/wip/ship-x\n\ncccc\trefs/heads/wip/ship\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship
  assert_success
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  item ship 'board:dotfiles:ship it' agent
  printf 'aaaa\trefs/heads/ship\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:me/.dotfiles-private#42, left open for the final landing'
  # a repo that is no dotfiles half asks the pair nothing
  rm "$NOTES_FIXTURE/heads.of.pub"
  : >"$LOG"
  echo git@github.com:o/r.git >"$NOTES_FIXTURE/origin.url"
  echo https://github.com/o/r/pull/42 >"$NOTES_FIXTURE/url"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_success
  run grep 'ls-remote --heads' "$LOG"
  assert_failure
}

@test "a dotfiles landing that cannot read its pair under the forgejo hold requeues its item behind it and exits 6, else refuses (ar-9614)" {
  # NEGATIVE CONTROL: before ar-9614 a failed pair read under the forgejo hold died "re-run", so a dispatched session kept
  # its green PR open for hours (#5759, #5760, #5770 on 2026-12-13).
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  touch "$NOTES_FIXTURE/remote.fail"
  # no hold in force: the refusal says re-run, as before
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: listing the branches of '"$BATS_TEST_TMPDIR"'/pub named for ship failed, nothing touched'
  "$REPO_ROOT/.local/bin/agent-hold" set forgejo --kind resource --by ar-9017 "the private forge answers 403"
  # a hand session is told the requeue command, and the item stays as it was
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'failed while forgejo since'
  assert_output --partial 'put ship behind it (agent-queue requeue ship --hold forgejo)'
  [ -n "$(find "$AGENT_QUEUE_DIR/running" -name '*-ship.md')" ] || fail 'a hand landing moved the item'
  # the split search of both owners takes the same way while the hold is in force
  rm "$NOTES_FIXTURE/remote.fail"
  touch "$NOTES_FIXTURE/search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'the search for open PRs naming ship failed while forgejo since'
  rm "$NOTES_FIXTURE/search.fail"
  touch "$NOTES_FIXTURE/remote.fail"
  # the item's own session requeues it behind the hold, the PR in open_pr:, and exits 6
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'ship is requeued behind hold forgejo with me/.dotfiles-private#42 in open_pr:'
  assert_output --partial '(/wind-down, not auto)'
  run cat "$(find "$AGENT_QUEUE_DIR/done" -name '*-ship.md')"
  assert_success
  assert_line 'end_reason: returned'
  assert_line 'tags: hold/forgejo'
  assert_line 'open_pr: me/.dotfiles-private#42'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "the pair search lists a PR found under both owners once, and skips a checkout whose origin is the other forge's mirror (ar-8414)" {
  forgejo
  echo git@github.com:mirror/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5300,"repository":{"nameWithOwner":"ORG/.dotfiles"},"body":"Item: ship"},{"number":5300,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'ORG/.dotfiles#5300 is open and names ship'
  refute_output --partial '#5300 org/.dotfiles#5300'
  run grep -c 'owner=mirror' "$LOG"
  assert_output 0
}

@test "a private dotfiles landing's plan naming an open public PR in the pair's GitHub owner refuses a full landing (ar-8465)" {
  # NEGATIVE CONTROL: before ar-8465 the plan's search listed only the PR's own owner, so the plan gate never saw
  # org/.dotfiles#5212, named in the plan with no Item: line, and the private landing closed the item (ar-8414 review).
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"No item line."}]' >"$NOTES_FIXTURE/search.owner.org.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf '%s\n' '# ship' '' 'Waits on org/.dotfiles#5212.' '' '## Phases' '' '- [ ] land it' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "org/.dotfiles#5212 is open and named by the plan $HOME/.agent/plans/_live/ship.md"
  run grep -c '^gh search prs --owner org .*--limit 1000' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "the plan gate lists a PR found under both GitHub owners once (ar-8465)" {
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"No item line."}]' >"$NOTES_FIXTURE/search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf 'Waits on org/.dotfiles#5212.\n' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'org/.dotfiles#5212 is open and named by the plan'
  refute_output --partial 'org/.dotfiles#5212 org/.dotfiles#5212'
}

@test "a full page of open Forgejo PRs with long bodies is read past ARG_MAX, and the PR naming the item still refuses" {
  # NEGATIVE CONTROL: before ar-7690 each page was joined by passing every body so far back to jq as
  # --argjson; 50 bodies of 3 KB passed the 128 KB argument limit, so landing .dotfiles-private#209
  # failed "Argument list too long" (2026-12-05).
  forgejo
  jq -nc '[range(49) | {number: (. + 100), repository: {full_name: "o/p"}, body: ("x" * 3000)}] + [{number: 7, repository: {full_name: "o/p"}, body: ("x" * 3000 + "\nItem: ship")}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  refute_output --partial 'Argument list too long'
  assert_output --partial 'o/p#7 is open and names ship'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=2$' "$LOG"
  assert_output 1
}

@test "an open Forgejo PR the item's plan names, with no Item: line, refuses a full landing; --partial lands" {
  # NEGATIVE CONTROL: before ar-7466 the split search read only Item: lines, so public #3979 closed hc-730
  # while Forgejo .dotfiles-private#1, named in its plan with no Item: line, was still open (2026-11-30).
  forgejo
  printf '%s' '[{"number":1,"repository":{"full_name":"o/.p"},"body":"The flip."}]' >"$NOTES_FIXTURE/fj.search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf '%s\n' '# ship' '' '- Blocked on the label for Forgejo `.P#1` (ask x).' '' '## Phases' '' '- [ ] land it' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "o/.p#1 is open and named by the plan $HOME/.agent/plans/_live/ship.md, so ship's work is not all landed, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/.p#1 with the full flags (agent-land 1 --repo o/.p --item ship)"
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
  # Once that PR is no longer open, the final landing closes the item.
  echo '[]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial 'item: ship done with pr:o/r#42'
}

@test "the plan gate passes an open PR it names whose Item: line names another item: that is the other item's work" {
  mkdir -p "$HOME/.agent/plans/_live"
  printf 'Waits on o/p#43.\n' >"$HOME/.agent/plans/_live/ship.md"
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"Item: other"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "the plan gate reads repo-named refs and URLs, never a bare #N, another owner or this PR itself" {
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"No item line."},{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  for ref in 'p #43' 'o/p#43' 'https://github.com/o/p/pull/43'; do
    printf 'Waits on %s.\n' "$ref" >"$HOME/.agent/plans/_live/ship.md"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'o/p#43 is open and named by the plan'
  done
  printf '%s\n' 'Landed as #43, and o/r#42 is this one; x/p#43 is elsewhere.' '- [x] earlier (#43)' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "a GitHub owner with no Forgejo user has no Forgejo PRs, so the split search passes it" {
  # NEGATIVE CONTROL: before ar-7359 the owner was read from the search's 400, which a token without
  # read:issue never reached (a 403 for every owner), so every landing of that org was refused.
  forgejo
  touch "$NOTES_FIXTURE/fj.user.none" "$NOTES_FIXTURE/fj.search.bad400"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
  run grep -c '^curl GET users/o$' "$LOG"
  assert_output 1
  run grep -c 'issues/search' "$LOG"
  assert_output 0
}

@test "an owner lookup that gets no answer goes on to the search, which still refuses a failure" {
  forgejo
  touch "$NOTES_FIXTURE/fj.user.down" "$NOTES_FIXTURE/fj.search.bad400"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: '
}

@test "an owner lookup that is not Forgejo's own 'does not exist' goes on to the search, which still refuses a failure" {
  forgejo
  touch "$NOTES_FIXTURE/fj.search.bad400"
  for f in fj.user.proxy404 fj.user.403 ''; do
    [ -z "$f" ] || touch "$NOTES_FIXTURE/$f"
    : >"$LOG"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'split: the search for open PRs naming ship failed'
    run grep -c 'issues/search' "$LOG"
    assert_output 1
    [ -z "$f" ] || rm "$NOTES_FIXTURE/$f"
  done
}

@test "a failed split search refuses the full landing with nothing touched" {
  touch "$NOTES_FIXTURE/search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: gh: API rate limit exceeded (HTTP 403); re-run'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "an item whose pr: lists two open PRs lands one --partial, then the other closes it with both merges" {
  # NEGATIVE CONTROL: before ar-1267 the --partial landing refused "o/p#43, which is OPEN: land it first
  # (... --partial)", and so did the other, so neither could land (ar-314, 2026-11-09).
  agent-queue set ship 'pr=o/r#42 o/p#43' >/dev/null
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line --partial 'item: ship partial with pr:o/r#42'
  assert_line --partial '; merged: waits for o/p#43, still open, left open for the final landing'
  # merged: cannot list #42 beside an open #43 and stay in step, so it waits empty for the final landing.
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, (.merged // "")] | join("|")' <<<"$output")" 'running|yes|o/r#42 o/p#43|'
  [ -z "$(board_calls)" ] || fail 'partial landing closed the row'
  # A re-run of the partial landing (now MERGED) leaves the same record.
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, (.merged // "")] | join("|")' <<<"$output")" 'running|yes|o/r#42 o/p#43|'
  # The final landing reads #42's merge from gh and records both, in step.
  echo '{"state":"MERGED","mergeCommit":{"oid":"abcdef0123456789abcdef0123456789abcdef01"}}' >"$NOTES_FIXTURE/prior.json"
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'landed #43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.partial // ""), .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/p#43|abcdef0123456789abcdef0123456789abcdef01 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/p#43'
  run board_calls
  assert_output --partial 'done ship it --proof pr:o/p#43'
}

@test "a partial landed, then handed off --await on the final PR, lands that PR with both merges in step (ar-9229)" {
  # NEGATIVE CONTROL: before ar-9229 the handoff added o/p#43 to pr: beside #42's merged: sha, so the lists
  # read two refs and one merge and the final landing died "out of step" in settle_prior (ar-9096's #5683).
  # Before ar-11355 it added o/p#43 and dropped merged:, and a store merge with an older copy brought merged: back.
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.partial, .pr, .merged] | join("|")' <<<"$output")" 'yes|o/r#42|fedcba9876543210fedcba9876543210fedcba98'
  echo 'final landing waits on its checks' >"$HOME/handoff-note.md"
  MERGE_PROOF_BRANCH=main run agent-queue handoff ship --note "$HOME/handoff-note.md" --dir "$SANDBOX" --await o/p#43
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .awaiting, .pr, (.merged // ""), .open_pr] | join("|")' <<<"$output")" \
    'review|yes|o/p#43|o/r#42|fedcba9876543210fedcba9876543210fedcba98|o/p#43'
  # The lander dispatch starts for the green PR: the final landing adds #43 beside #42's recorded merge, which it
  # reads from no forge (gh answers OPEN for an earlier PR here, and settle_prior would refuse that).
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  refute_output --partial 'out of step'
  assert_line 'landed #43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.partial // ""), .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/p#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/p#43'
}

@test "an earlier PR closed unmerged, or lists out of step, refuse before the merge with the way out" {
  agent-queue set ship pr=o/p#1794 >/dev/null
  echo '{"state":"CLOSED","mergeCommit":null}' >"$NOTES_FIXTURE/prior.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'queue item ship records o/p#1794, closed unmerged or not found: drop it from'
  agent-queue set ship 'pr=o/p#1794 o/q#7' merged=abcdef0123456789abcdef0123456789abcdef01 >/dev/null
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'out of step'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "partial protects an already merged PR and refuses a finished item or plan phase" {
  echo MERGED >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '.state + " " + .partial' <<<"$output")" 'running yes'
  run "$LAND" 42 --item ship --partial --plan "$PLAN" --phase '6. agent-land'
  assert_failure 2
  run "$LAND" 42 --item ship
  assert_success
  run "$LAND" 42 --item ship --partial
  assert_failure 2
  assert_output --partial 'already done'
}

@test "partial dry run describes keeping the item and row open" {
  run "$LAND" 42 --item ship --partial --dry-run
  assert_success
  assert_output --partial 'partial=yes once #42 is merged'
  assert_output --partial 'board: left open until the final landing'
  refute_output --partial 'move ship done'
  refute_output --partial 'board: notes'
  refute_output --partial 'split:'
}

@test "the final second PR retries a failed board step after a partial first landing" {
  run "$LAND" 42 --item ship --partial
  assert_success
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  cp "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-working"
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/notes"
  run "$LAND" 43 --item ship
  assert_failure 1
  assert_output --partial 'board failed:'
  run agent-queue show ship --json
  assert_equal "$(jq -r '.state + " " + .closing_pr' <<<"$output")" 'done o/p#43'
  cp "$SANDBOX/bin/notes-working" "$SANDBOX/bin/notes"
  run "$LAND" 43 --item ship
  assert_success
  assert_output --partial 'board: closed "ship it" with pr:o/p#43'
}

@test "a brief with two PRs in one repo lands both on its one item: the first --partial, the second closes it" {
  # NEGATIVE CONTROL: before ar-2044 the second PR was refused as "an item carries one PR per repo",
  # so release-windows-only filed ucp-1987 for #2397 (2026-11-12).
  run "$LAND" 42 --item ship --partial
  assert_success
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'landed #43'
  assert_output --partial 'board: closed "ship it" with pr:o/r#43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/r#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/r#43'
  # Once done, the rule holds again: a third PR in o/r is a second task.
  echo https://github.com/o/r/pull/44 >"$NOTES_FIXTURE/url"
  run "$LAND" 44 --item ship
  assert_failure 2
  assert_output --partial 'an item carries one PR per repo'
}

@test "an open item not marked partial still refuses a second PR in a repo it carries" {
  agent-queue set ship pr=o/r#42 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  run "$LAND" 43 --item ship
  assert_failure 2
  assert_output --partial 'an item carries one PR per repo'
  assert_output --partial 'queue item ship is open and already carries o/r#42'
  assert_output --partial 'agent-queue set ship partial=yes and re-run'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  # The way out the refusal names lands it beside #42 and closes the item.
  agent-queue set ship partial=yes >/dev/null
  run "$LAND" 43 --item ship
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .pr] | join("|")' <<<"$output")" 'done|o/r#42 o/r#43'
}

@test "--dry-run refuses a second PR in one repo on an open or done item like the real run" {
  AQ_PR_PROVEN=1 agent-queue set ship pr=o/r#42 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship is open and already carries o/r#42, and an item carries one PR per repo'
  assert_output --partial 'agent-queue set ship partial=yes and re-run'
  run grep -c '^gh ' "$LOG"
  assert_output 0

  # --partial, partial=yes, or another repo (--repo o/p) passes --dry-run.
  run "$LAND" 43 --item ship --partial --dry-run
  assert_success
  run "$LAND" 43 --item ship --repo o/p --dry-run
  assert_success
  agent-queue set ship partial=yes >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_success
  agent-queue set ship partial= >/dev/null

  # A done item also refuses a second PR in the same repo on --dry-run.
  agent-queue move ship done --status ok >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship is done and already carries o/r#42, and an item carries one PR per repo'
}
