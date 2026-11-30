#!/usr/bin/env bats
# agent-queue PR reads: which forge a recorded PR is read on. The rule is so_forge_remote's, the one
# agent-land lands by (session-outcomes.sh so_forgejo_repo). The marker-only case is in agent_queue.bats.

load 'common'

# 2026-11-30: personal-sites' origin was Forgejo before it committed the marker; its PRs were read on GitHub,
# which held only #1-#3, so open_pr #15 read empty and agent-land's validate item was held (ar-6900).
@test "a pr: tag on an unmarked repo whose origin is on Forgejo reads Forgejo's API, as agent-land lands it (negative control: origin on GitHub asks gh)" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache" AGENT_QUEUE_PR_TTL=0
  git -C "$REPO" remote add origin https://git.example.test/o/game.git
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; exit 1"
  printf '#!/usr/bin/env bash\necho sekret\n' > "$SANDBOX/bin/rbw-fj"
  printf '#!/usr/bin/env bash\nurl=${*: -1}; echo "$url" >> "%s/fj.urls"\ncase "$url" in */pulls/5) cat "%s/fj.pr" ;; *) exit 22 ;; esac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/curl-fj"
  chmod +x "$SANDBOX/bin/rbw-fj" "$SANDBOX/bin/curl-fj"
  export SO_CURL=curl-fj SO_RBW=rbw-fj SO_FORGEJO_HOSTS=git.example.test
  echo '{"number": 5, "state": "open", "merged": false, "head": {"sha": "h1"}}' > "$SANDBOX/fj.pr"
  legacy blocked "tags: pr:kblack0610/game#5" --project game "a"
  "$AQ" list --json >/dev/null
  [ "$(cat "$SANDBOX/pr-cache/kblack0610_game_5")" = OPEN ] || fail "open PR read as '$(cat "$SANDBOX/pr-cache/kblack0610_game_5")'"
  grep -qx 'https://git.example.test/api/v1/repos/o/game/pulls/5' "$SANDBOX/fj.urls" || fail "Forgejo not asked"
  [ ! -e "$SANDBOX/gh.log" ] || fail "gh was asked: $(cat "$SANDBOX/gh.log")"
  # Negative control: the same repo with its origin on GitHub is read by gh.
  git -C "$REPO" remote set-url origin https://github.com/o/game.git
  "$AQ" list --json >/dev/null
  grep -q '^gh pr view 5' "$SANDBOX/gh.log" || fail "gh not asked for a GitHub origin: $(cat "$SANDBOX/gh.log" 2>/dev/null)"
}

@test "an urgent item's PR on an unmarked repo whose origin is on Forgejo gets no ci-front: gh is never called (negative control: origin on GitHub is labelled)" {
  : > "$SANDBOX/gh.log"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\""
  export SO_FORGEJO_HOSTS=git.example.test
  git -C "$REPO" remote add origin https://git.example.test/Org/game.git
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr=Org/game#8 priority=urgent >/dev/null
  assert_equal "$(cat "$SANDBOX/gh.log")" ""
  git -C "$REPO" remote set-url origin https://github.com/Org/game.git
  "$AQ" bump own urgent >/dev/null
  assert_equal "$(cat "$SANDBOX/gh.log")" "gh pr edit 8 -R Org/game --add-label ci-front"
}
