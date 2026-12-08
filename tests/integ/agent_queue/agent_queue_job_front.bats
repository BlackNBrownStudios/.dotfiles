#!/usr/bin/env bats
# agent-queue job items and ci-front: an item that runs a runner command, and the label an urgent item puts on its PR.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 7 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

# A job item (ar-3040): `--mode job --run "<runner> [args]"` queues an agentctl runner run, no model session.
job_runner_conf() { # <name> [KIND] [EFFECT]
  mkdir -p "$SANDBOX/agents"
  printf 'NAME=%s\nKIND=%s\nEFFECT=%s\n' "$1" "${2:-oneshot}" "${3:-none}" > "$SANDBOX/agents/$1.conf"
  export AGENTCTL_CONF_DIR="$SANDBOX/agents"
}

@test "a job item is written with its run:, light weight and mode" {
  job_runner_conf game-build
  unset AGENT_CALLER_FAKE # a hand caller goes through admission itself
  run "$AQ" add --project game --mode job --run "game-build all beta" --tags "at:01:00" --slug nightly-build
  assert_success
  assert_output --partial "queued nightly-build"
  f="$(item queued nightly-build)"
  [ "$(field "$f" mode)" = job ]
  [ "$(field "$f" run)" = "game-build all beta" ]
  [ "$(field "$f" weight)" = light ]
  # The task text is the command when none is given, so the views have a title.
  run awk 'f { print } $0 == "---" { f = 1 }' "$f"
  assert_output "job: game-build all beta"
}

@test "a job item files no story row: its command is its record, so a failed job has no row to un-start" {
  story_notes
  job_runner_conf game-build
  # Negative control: a plain add under the same project files its row through notes.
  run "$AQ" add --project level --slug plain "feat(menu): plain"
  assert_success
  [ "$(grep -c '^notes .* add ' "$NOTES_FIXTURE/calls.log")" = 1 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --mode job --run "game-build all beta" --slug nightly-row
  assert_success
  [ "$(grep -c '^notes .* add ' "$NOTES_FIXTURE/calls.log")" = 0 ]
  [ -z "$(field "$(item queued nightly-row)" row)" ]
}

@test "set run= goes through the same runner check as add --run: a runner with no conf or an EFFECT that acts is refused" {
  job_runner_conf game-build
  job_runner_conf actor oneshot acts
  run "$AQ" add --project game --mode job --run "game-build all beta" --slug j-set
  assert_success
  run "$AQ" set j-set "run=ghost all"
  assert_failure
  assert_output --partial "names no agentctl runner"
  run "$AQ" set j-set "run=actor all"
  assert_failure
  assert_output --partial "EFFECT=acts"
  run "$AQ" set j-set "run=game-build all stable"
  assert_success
  [ "$(field "$(item queued j-set)" run)" = "game-build all stable" ]
}

@test "add --mode job without --run exits non-zero, and --run without --mode job is refused" {
  job_runner_conf game-build
  run "$AQ" add --project game --mode job --slug no-run "build it"
  assert_failure
  assert_output --partial "--mode job needs --run"
  run "$AQ" add --project game --run "game-build all beta" --slug no-mode "build it"
  assert_failure
  assert_output --partial "--run is the command of a --mode job item"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
}

@test "--mode job --plan and --mode job --running are refused" {
  job_runner_conf game-build
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/plan.md"
  run "$AQ" add --project game --mode job --run "game-build all beta" --plan "$SANDBOX/plan.md"
  assert_failure
  assert_output --partial "--plan items are queued oneshot items"
  run "$AQ" add --project game --mode job --run "game-build all beta" --running --slug j-running
  assert_failure
  assert_output --partial "no --running"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
}

@test "a job item names a real runner that runs no model: no conf, KIND=call and EFFECT=acts are refused" {
  job_runner_conf game-build
  run "$AQ" add --project game --mode job --run "ghost all" --slug j-ghost
  assert_failure
  job_runner_conf caller call
  run "$AQ" add --project game --mode job --run "caller x" --slug j-call
  assert_failure
  assert_output --partial "KIND=call"
  job_runner_conf thinker oneshot acts
  run "$AQ" add --project game --mode job --run "thinker x" --slug j-model
  assert_failure
  assert_output --partial "EFFECT=acts"
  job_runner_conf daemon persistent
  run "$AQ" add --project game --mode job --run "daemon x" --slug j-daemon
  assert_failure
  assert_output --partial "KIND=persistent"
  job_runner_conf retrier oneshot none
  printf 'RESTART=on-abnormal\n' >> "$SANDBOX/agents/retrier.conf"
  run "$AQ" add --project game --mode job --run "retrier x" --slug j-retry
  assert_failure
  assert_output --partial "RESTART=on-abnormal"
  sed -i "s/^RESTART=.*/RESTART=no/" "$SANDBOX/agents/retrier.conf"
  run "$AQ" add --project game --mode job --run "retrier x" --slug j-retry-no
  assert_success
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null | grep -v j-retry-no)" ]
}

@test "only the human queues a job item: a dispatched session's add is refused" {
  job_runner_conf game-build
  unset AGENT_CALLER_FAKE
  printf 'slug: runner\nproject: game\npriority: high\nfrom: human\norigin: run\nqueued: 2026-11-26T00:00:00Z\n---\nthe session\n' > "$SANDBOX/runner.md"
  mkdir -p "$AGENT_QUEUE_DIR/running" && cp "$SANDBOX/runner.md" "$AGENT_QUEUE_DIR/running/2026-11-26T00-00-00-runner.md"
  run env AGENT_QUEUE_ITEM=runner "$AQ" add --project game --priority normal --mode job --run "game-build all beta" --slug j-agent
  assert_failure
  assert_output --partial "--mode job goes straight into the queue only from the human"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*j-agent* 2>/dev/null)" ]
  # Negative control: the same add at a terminal queues.
  run "$AQ" add --project game --mode job --run "game-build all beta" --slug j-hand
  assert_success
}

@test "a gated job item stays in the queue with its holds: a board row cannot carry --run, so it is not filed as one" {
  job_runner_conf game-build
  run "$AQ" add --project game --mode job --run "game-build all beta" --tags "at:23:00 hold:unity" --slug gated
  assert_success
  assert_output --partial "queued gated"
  f="$(item queued gated)"
  [ "$(field "$f" run)" = "game-build all beta" ]
  [ "$(field "$f" tags)" = "at:23:00 hold:unity" ]
  run "$AQ" list --state queued
  assert_output --partial "gated"
  # A plain item with the same tags waits in the queue the same way (ar-3628 P3).
  run "$AQ" add --project game --tags "at:23:00" --slug plain "feat(menu): plain"
  assert_success
  [ "$(field "$(item queued plain)" tags)" = "at:23:00" ]
  # A wait on a board row has no form on a queued item.
  run "$AQ" add --project game --mode job --run "game-build all beta" --after gm-7 --slug on-row
  assert_failure
  assert_output --partial "waits on queue items"
}

# ci-front P1 (plan fix-ci-sparkling-rabbit): the PR label ci-front is a projection of priority: urgent, with its item live.
# front_sync is its one writer; gh logs one line per call, and an edit that carries "fail" in $FRONT_GH_FAIL fails.
front_gh() {
  : > "$SANDBOX/gh.log"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; [ -z \"\${FRONT_GH_FAIL-}\" ] || [[ \"\$*\" != *\"\$FRONT_GH_FAIL\"* ]] || { echo 'GraphQL: boom' >&2; exit 1; }"
}

front_log() { cat "$SANDBOX/gh.log"; }

@test "an urgent item's GitHub PR carries ci-front: a bump or an open_pr on an urgent item puts it on, a bump down or a close takes it off" {
  front_gh
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  # Normal work costs no gh call (negative control), whether it sets a PR or closes.
  "$AQ" set own open_pr=Org/game#8 >/dev/null
  assert_equal "$(front_log)" ""
  # Urgent adds it, once: a second sync of the same PR is no second write.
  "$AQ" bump own urgent >/dev/null
  assert_equal "$(front_log)" "gh pr edit 8 -R Org/game --add-label ci-front"
  [ "$(field "$(item running own)" front)" = "Org/game#8" ]
  "$AQ" set own open_pr=Org/game#8 >/dev/null
  [ "$(front_log | wc -l)" -eq 1 ]
  # A new PR on the urgent item gets it too.
  "$AQ" set own open_pr="Org/game#8 Org/game#9" >/dev/null
  assert_equal "$(front_log | tail -1)" "gh pr edit 9 -R Org/game --add-label ci-front"
  # Down takes both off and clears the record.
  "$AQ" bump own normal >/dev/null
  front_log | grep -qx "gh pr edit 8 -R Org/game --remove-label ci-front"
  front_log | grep -qx "gh pr edit 9 -R Org/game --remove-label ci-front"
  [ -z "$(field "$(item running own)" front)" ]
  # Up again, then a close takes it off.
  "$AQ" bump own urgent >/dev/null
  : > "$SANDBOX/gh.log"
  "$AQ" move own done --status failed >/dev/null
  front_log | grep -qx "gh pr edit 8 -R Org/game --remove-label ci-front"
  [ -z "$(field "$(done_item own)" front)" ]
}

@test "a PR given as a URL is stored owner/repo#N, so an urgent item's PR still gets ci-front (ar-7472)" {
  front_gh
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr=https://github.com/Org/game/pull/8 priority=urgent >/dev/null
  [ "$(field "$(item running own)" open_pr)" = "Org/game#8" ]
  assert_equal "$(front_log)" "gh pr edit 8 -R Org/game --add-label ci-front"
  # pr= too, a Forgejo /pulls/ URL and a trailing path, each once beside a ref already in the short form.
  "$AQ" set own pr="Org/game#8, https://git.example/Org/srv/pulls/3/files" >/dev/null
  [ "$(field "$(item running own)" pr)" = "Org/game#8 Org/srv#3" ]
}

@test "a cancelled urgent item gives its PR's ci-front back" {
  front_gh
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr=Org/game#8 priority=urgent >/dev/null
  assert_equal "$(front_log)" "gh pr edit 8 -R Org/game --add-label ci-front"
  CLAUDE_CODE_SESSION_ID=sess-1 run "$AQ" cancel own --why "superseded"
  assert_success
  front_log | grep -qx "gh pr edit 8 -R Org/game --remove-label ci-front"
}

@test "a failed label write leaves the item unrecorded and the next set retries it, never failing the set" {
  front_gh
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  FRONT_GH_FAIL="--add-label" run "$AQ" set own open_pr=Org/game#8 priority=urgent
  assert_success
  assert_output --partial "ci-front not put on Org/game#8"
  [ -z "$(field "$(item running own)" front)" ]
  # An error that is not about the label never rewrites the repo's label (negative control for the create below).
  ! front_log | grep -q "label create"
  run "$AQ" bump own urgent
  assert_success
  [ "$(field "$(item running own)" front)" = "Org/game#8" ]
  # A label the repo lacks is made on first use.
  front_gh
  "$AQ" add --project game --running --from shepherd --slug two "two" >/dev/null
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; [[ \"\$*\" != 'pr edit 4 '* ]] || [ -e \"$SANDBOX/made\" ] || { echo \"could not add label: 'ci-front' not found\" >&2; exit 1; }; [[ \"\$*\" != 'label create'* ]] || : > \"$SANDBOX/made\""
  "$AQ" set two open_pr=Org/game#4 priority=urgent >/dev/null
  front_log | grep -q "^gh label create ci-front -R Org/game"
  [ "$(field "$(item running two)" front)" = "Org/game#4" ]
}

@test "a Forgejo-canonical PR gets no ci-front: gh is never called for it" {
  front_gh
  mkdir -p "$REPO/.forgejo/workflows"; : > "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  # so_pr_dir names the checkout only when one of its remotes is the PR's repo.
  git -C "$REPO" remote add origin https://github.com/Org/game.git
  "$AQ" set own open_pr=Org/game#8 priority=urgent >/dev/null
  assert_equal "$(front_log)" ""
  [ -z "$(field "$(item running own)" front)" ]
  # Negative control: the same item on a GitHub repo is labelled.
  rm "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  "$AQ" bump own urgent >/dev/null
  assert_equal "$(front_log)" "gh pr edit 8 -R Org/game --add-label ci-front"
}

# The cap (2026-12-08): at most max_per_repo PRs of one repo carry ci-front, the oldest urgent items first.
front_cap() { printf '{"max_per_repo": %s}\n' "$1" > "$SANDBOX/front.json"; export AGENT_QUEUE_FRONT_CONF="$SANDBOX/front.json"; }
front_urgent() { # <slug> <pr number> <queued>
  "$AQ" add --project game --running --from shepherd --slug "$1" "$1 work" >/dev/null
  sed -i "s/^queued: .*/queued: $3/" "$(item running "$1")"
  "$AQ" set "$1" open_pr="Org/game#$2" priority=urgent >/dev/null
}

@test "ci-front is capped per repo: a PR past the cap stays on the pool, and takes the slot a closed item frees, oldest first" {
  front_gh
  front_cap 1
  front_urgent first 1 2026-12-08T10:00:00Z
  front_urgent newer 3 2026-12-08T12:00:00Z
  front_urgent older 2 2026-12-08T11:00:00Z
  # Only the first is labelled; the others cost no gh call and no record.
  assert_equal "$(front_log)" "gh pr edit 1 -R Org/game --add-label ci-front"
  [ -z "$(field "$(item running newer)" front)" ]
  [ -z "$(field "$(item running older)" front)" ]
  # Re-syncing a held-back item changes nothing while the slot is taken.
  "$AQ" bump newer urgent >/dev/null
  [ "$(front_log | wc -l)" -eq 1 ]
  # The slot frees: the older of the two waiting takes it, the newer stays on the pool.
  "$AQ" move first done --status ok >/dev/null
  front_log | grep -qx "gh pr edit 1 -R Org/game --remove-label ci-front"
  front_log | grep -qx "gh pr edit 2 -R Org/game --add-label ci-front"
  ! front_log | grep -q "pr edit 3 "
  [ "$(field "$(item running older)" front)" = "Org/game#2" ]
  [ -z "$(field "$(item running newer)" front)" ]
  # A bump down frees the slot too.
  "$AQ" bump older normal >/dev/null
  front_log | grep -qx "gh pr edit 3 -R Org/game --add-label ci-front"
  [ "$(field "$(item running newer)" front)" = "Org/game#3" ]
}

@test "the ci-front cap is per repo, and a cap of 2 is the default with no config" {
  front_gh
  export AGENT_QUEUE_FRONT_CONF="$SANDBOX/absent.json"
  front_urgent a 1 2026-12-08T10:00:00Z
  front_urgent b 2 2026-12-08T10:01:00Z
  front_urgent c 3 2026-12-08T10:02:00Z
  "$AQ" add --project game --running --from shepherd --slug other "other work" >/dev/null
  "$AQ" set other open_pr=Org/srv#7 priority=urgent >/dev/null
  front_log | grep -qx "gh pr edit 1 -R Org/game --add-label ci-front"
  front_log | grep -qx "gh pr edit 2 -R Org/game --add-label ci-front"
  ! front_log | grep -q "pr edit 3 "
  front_log | grep -qx "gh pr edit 7 -R Org/srv --add-label ci-front"
}

@test "one item's two PRs in one repo share the cap, a cap of 0 labels none, and a bad config falls back to 2" {
  front_gh
  front_cap 1
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  "$AQ" set own open_pr="Org/game#1 Org/game#2" priority=urgent >/dev/null
  assert_equal "$(front_log)" "gh pr edit 1 -R Org/game --add-label ci-front"
  [ "$(field "$(item running own)" front)" = "Org/game#1" ]
  front_cap 0
  "$AQ" add --project game --running --from shepherd --slug zero "zero" >/dev/null
  "$AQ" set zero open_pr=Org/other#5 priority=urgent >/dev/null
  ! front_log | grep -q "pr edit 5 "
  printf 'not json' > "$SANDBOX/front.json"
  "$AQ" add --project game --running --from shepherd --slug bad "bad" >/dev/null
  "$AQ" set bad open_pr="Org/bad#1 Org/bad#2 Org/bad#3" priority=urgent >/dev/null
  [ "$(front_log | grep -c 'Org/bad')" -eq 2 ]
}

@test "a failed label add leaks no slot: the claim is undone, so the next item takes it" {
  front_gh
  front_cap 1
  "$AQ" add --project game --running --from shepherd --slug own "own work" >/dev/null
  FRONT_GH_FAIL="--add-label" "$AQ" set own open_pr=Org/game#1 priority=urgent >/dev/null 2>&1
  [ -z "$(field "$(item running own)" front)" ]
  front_urgent next 2 2026-12-08T12:00:00Z
  [ "$(field "$(item running next)" front)" = "Org/game#2" ]
}

@test "a failed label removal keeps the slot counted, so the cap holds until the label is off" {
  front_gh
  front_cap 1
  front_urgent first 1 2026-12-08T10:00:00Z
  front_urgent second 2 2026-12-08T11:00:00Z
  FRONT_GH_FAIL="--remove-label" "$AQ" bump first normal >/dev/null 2>&1
  [ "$(field "$(item running first)" front)" = "Org/game#1" ]
  [ -z "$(field "$(item running second)" front)" ]
  ! front_log | grep -q "pr edit 2 "
}
