#!/usr/bin/env bats
# A part of fleet_dispatch_start_harness.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 89 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
load 'fleet_dispatch_start_harness'


@test "trainee-review: a run with no diff says what ended its session (provider, timeout), and 'stopped with no diff and no .no-diff marker' only when the model finished its turn" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  m="$SANDBOX/main" && git init -q "$m" && printf 'a\n' > "$m/menu.txt"
  git -C "$m" add menu.txt && git -C "$m" -c user.name=t -c user.email=t@t commit -qm base
  w="$SANDBOX/wt" && git -C "$m" worktree add -q "$w" 2>/dev/null
  # The item's host is dropped: the review runs where the run ran, so it reads this machine's opencode.db.
  for spec in "t-prov|error|provider.rate-limit|60|paid:glm's session ended on a provider refusal or error (end provider" \
              "t-time|tool-calls|-|10800|paid:glm's session ran out its harness timeout (end timeout" \
              't-stop|stop|-|60|paid:glm stopped with no diff and no .no-diff marker (session end: stopped)' \
              't-int|error|provider.internal|60|paid:glm'"'"'s session ended on a provider refusal or error (end provider'; do
    IFS='|' read -r slug finish etype secs want <<<"$spec"
    agent-queue add --project game --slug "$slug" --priority high --tags tier1 "Fix the $slug title #pts/1" >/dev/null
    agent-queue set "$slug" agent=paid model=glm trainee=paid:glm host=elsewhere "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
    agent-queue claim "$slug" --sid "ses_eval${slug#t-}" >/dev/null
    oc_session "ses_eval${slug#t-}" "$finish|$etype" "$secs"
    run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review $slug"
    assert_success
    assert_output --partial "trainee-reject: $slug is back in the queue, on claude: $want"
  done
  # An end outside the model is queued again unrated, with that end on the item, and never filed as the trainee's redo.
  grep -qx 'model-lane outcome run-t-prov unrated --why paid:glm'"'"'s session ended on a provider refusal or error (end provider: a rate limit, budget or provider fault), with no diff --cause provider' "$NOTES_FIXTURE/calls.log" || fail "a provider end filed no unrated run: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qx 'model-lane outcome run-t-prov unrated --cause provider' "$NOTES_FIXTURE/calls.log" || fail "a provider end's requeue filed no unrated cause"
  grep -qx 'model-lane outcome run-t-time unrated --why paid:glm'"'"'s session ran out its harness timeout (end timeout), with no diff --cause timeout' "$NOTES_FIXTURE/calls.log" || fail "a timeout filed no unrated run"
  grep -qx 'model-lane outcome run-t-time unrated --cause timeout' "$NOTES_FIXTURE/calls.log" || fail "a timeout's requeue filed no unrated cause"
  ! grep -E 'run-t-(prov|time|int) redo' "$NOTES_FIXTURE/calls.log" || fail "an end outside the model was filed as a redo"
  assert_equal "$(agent-queue show t-prov --json | jq -r '[.state, .end_reason] | join(" ")')" 'queued provider'
  assert_equal "$(agent-queue show t-time --json | jq -r '[.state, .end_reason] | join(" ")')" 'queued timeout'
  # Negative control: the model finished its turn and left nothing, so that is the trainee's redo.
  grep -qx 'model-lane outcome run-t-stop redo --why paid:glm stopped with no diff and no .no-diff marker (session end: stopped) --cause reject' "$NOTES_FIXTURE/calls.log" || fail "a model that gave up is no redo"
  # --end takes an outside end only.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-stop --end stopped --why x
  assert_failure 2; assert_output --partial 'trainee-reject: --end is one of'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-stop --end timeout --cause blocked --why x
  assert_failure 2; assert_output --partial 'give one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-stop --cause provider --why x
  assert_failure 2; assert_output --partial '--cause is one of'
}

@test "trainee-review: a no-diff run that declares already-fixed or blocked files its run unrated with that cause, never a reject; an unknown word, no file, or a real diff beside the file is as before" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  m="$SANDBOX/main" && git init -q "$m" && printf 'a\n' > "$m/menu.md"
  git -C "$m" add menu.md && git -C "$m" -c user.name=t -c user.email=t@t commit -qm base
  w="$SANDBOX/wt" && git -C "$m" worktree add -q "$w" 2>/dev/null
  # slug|first line of .no-diff ("-" for no file)|the reject reason that results
  for spec in "t-fixed|Already-Fixed: the title is fine|paid:glm found the task already fixed in the code (already-fixed), with no diff" \
              "t-spc|already fixed, see menu.md|paid:glm found the task already fixed in the code (already-fixed), with no diff" \
              "t-pre|blockedness|paid:glm stopped with no diff and a .no-diff the review cannot read: its first word is neither already-fixed nor blocked (session end: not found)" \
              "t-block|blocked|paid:glm could not do the task without a human decision or access it lacks (blocked), with no diff" \
              "t-word|gave up|paid:glm stopped with no diff and a .no-diff the review cannot read: its first word is neither already-fixed nor blocked (session end: not found)" \
              "t-none|-|paid:glm stopped with no diff and no .no-diff marker (session end: not found)"; do
    IFS='|' read -r slug marker want <<<"$spec"
    agent-queue add --project game --slug "$slug" --priority high --tags tier1 "Fix the $slug title #pts/1" >/dev/null
    agent-queue set "$slug" agent=paid model=glm trainee=paid:glm "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
    rm -f "$w/.no-diff"; [ "$marker" = - ] || printf '%s\nmore\n' "$marker" > "$w/.no-diff"
    run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review $slug"
    assert_success
    assert_output --partial "trainee-reject: $slug is back in the queue, on claude: $want"
    [ ! -e "$w/.no-diff" ] || fail "$slug left its .no-diff in the worktree"
  done
  grep -qx 'model-lane outcome run-t-fixed unrated --why paid:glm found the task already fixed in the code (already-fixed), with no diff --cause already-fixed' "$NOTES_FIXTURE/calls.log" || fail "already-fixed filed no unrated run: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qx 'model-lane outcome run-t-fixed unrated --cause already-fixed' "$NOTES_FIXTURE/calls.log" || fail "already-fixed's requeue filed no unrated cause"
  grep -qx 'model-lane outcome run-t-block unrated --why paid:glm could not do the task without a human decision or access it lacks (blocked), with no diff --cause blocked' "$NOTES_FIXTURE/calls.log" || fail "blocked filed no unrated run"
  # The negative control: the unknown word and the missing file are still rejects of the trainee's run.
  grep -qx 'model-lane outcome run-t-word redo --why paid:glm stopped with no diff and a .no-diff the review cannot read: its first word is neither already-fixed nor blocked (session end: not found) --cause reject' "$NOTES_FIXTURE/calls.log" || fail "a no-diff run with an unknown word is no reject"
  grep -qx 'model-lane outcome run-t-none redo --why paid:glm stopped with no diff and no .no-diff marker (session end: not found) --cause reject' "$NOTES_FIXTURE/calls.log" || fail "a no-diff run with no file is no reject"
  # A real diff beside the marker is reviewed as a diff: the marker is not in the patch.
  agent-queue add --project game --slug t-diff --priority high --tags tier1 "Fix the t-diff title #pts/1" >/dev/null
  agent-queue set t-diff agent=paid model=glm trainee=paid:glm >/dev/null; agent-queue move t-diff running >/dev/null
  printf 'b\n' > "$w/menu.md"; printf 'blocked\n' > "$w/.no-diff"
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-diff"
  assert_success; assert_output --partial 'lanes.yaml names no trainee reviewer'
  refute_output --partial 'no diff'
}

@test "canary-close: an item closes by the oracle verdict (fail is failed, pass ok); a run that ended outside the model (provider, timeout) is queued again unrated, once" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  # fleet-bench canary verdict <run>: the verdict is the slug's own, so c-ok passes and c-bad fails.
  stub fleet-bench '[ "$1 $2" = "canary verdict" ] || exit 2
case "$3" in c-bad) echo fail ;; c-nr) echo not-run ;; c-none) echo "no score" >&2; exit 1 ;; *) echo pass ;; esac'
  FD="$REPO_ROOT/.local/bin/fleet-dispatch"
  for spec in "c-ok|stopped" "c-bad|stopped" "c-nr|stopped" "c-none|stopped" "c-prov|provider" "c-time|timeout"; do
    IFS='|' read -r slug end <<<"$spec"
    agent-queue add --project game --slug "$slug" --from canary --priority high --tags tier1 "Canary $slug #pts/1" >/dev/null
    agent-queue set "$slug" "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
    agent-queue set "$slug" "end_reason=$end" >/dev/null
    run "$FD" canary-close "$slug"
    if [ "$slug" = c-none ]; then assert_failure 1; else assert_success; fi
  done
  assert_equal "$(agent-queue show c-ok --json | jq -r '[.state, .status] | join(" ")')" 'done ok'
  assert_equal "$(agent-queue show c-bad --json | jq -r '[.state, .status, .outcome] | join(" ")')" 'done failed unrated'
  assert_equal "$(agent-queue show c-nr --json | jq -r '[.state, .status] | join(" ")')" 'done ok'
  # No score row for the run: the item stays open, not closed ok on a score that never ran.
  assert_equal "$(agent-queue show c-none --json | jq -r .state)" running
  # A canary's failed verdict is the task's, not the lane's: its model-lane run is filed unrated, never failed.
  grep -qx 'model-lane outcome run-c-bad unrated --cause close' "$NOTES_FIXTURE/calls.log" || fail "a failed canary was not filed unrated: $(cat "$NOTES_FIXTURE/calls.log")"
  ! grep -E 'run-c-bad failed' "$NOTES_FIXTURE/calls.log" || fail "a failed canary was charged to its lane"
  # Outside the model: back in the queue with its end, its run filed unrated (a provider end by itself, a timeout by its cause).
  assert_equal "$(agent-queue show c-prov --json | jq -r '[.state, .end_reason] | join(" ")')" 'queued provider'
  assert_equal "$(agent-queue show c-time --json | jq -r '[.state, .end_reason] | join(" ")')" 'queued timeout'
  grep -qx 'model-lane outcome run-c-prov unrated --cause provider' "$NOTES_FIXTURE/calls.log" || fail "a provider end filed no unrated run: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qx 'model-lane outcome run-c-time unrated --cause timeout' "$NOTES_FIXTURE/calls.log" || fail "a timeout filed no unrated run"
  ! grep -E 'run-c-(prov|time) redo' "$NOTES_FIXTURE/calls.log" || fail "an end outside the model was filed as a redo"
  # Once: the same item running again and ending outside the model again closes ok (its score row reads not run).
  agent-queue move c-time running >/dev/null; agent-queue set c-time end_reason=timeout >/dev/null
  run "$FD" canary-close c-time
  assert_success
  assert_equal "$(agent-queue show c-time --json | jq -r '[.state, .status] | join(" ")')" 'done ok'
  run "$FD" canary-close
  assert_failure 2
  run "$FD" canary-close no-such-item
  assert_failure 1
}

# 2026-11-30: 40 canary runs whose start failed closed their pane with no reason; reap read "session gone, no PR" (ar-7427).
@test "canary-close --no-start: a canary whose start failed closes cancelled with what the start printed, its run filed unrated" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  stub fleet-bench 'echo "fleet-bench $*" >> "$NOTES_FIXTURE/calls.log"; echo pass'
  FD="$REPO_ROOT/.local/bin/fleet-dispatch"
  for slug in c-dirty c-quiet; do
    agent-queue add --project game --slug "$slug" --from canary --priority high --tags tier1 "Canary $slug #pts/1" >/dev/null
    agent-queue set "$slug" "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
  done
  run "$FD" canary-close c-dirty --no-start $'canary: c-7: the tree has uncommitted changes\n M scripts/x.sh'
  assert_success
  assert_equal "$(agent-queue show c-dirty --json | jq -r '[.state, .status, .cancel_why] | join("|")')" 'done|cancelled|canary start failed: canary: c-7: the tree has uncommitted changes M scripts/x.sh'
  grep -qx 'model-lane outcome run-c-dirty unrated --cause cancel' "$NOTES_FIXTURE/calls.log" || fail "a failed start filed no unrated run: $(cat "$NOTES_FIXTURE/calls.log")"
  # No verdict is read: there was no run to score.
  ! grep -q 'fleet-bench canary verdict' "$NOTES_FIXTURE/calls.log" || fail "a failed start read a verdict"
  run "$FD" canary-close c-quiet --no-start ''
  assert_success
  assert_equal "$(agent-queue show c-quiet --json | jq -r .cancel_why)" 'canary start failed: it printed nothing'
  # Negative control: with no --no-start the same item reads its verdict and closes ok.
  agent-queue add --project game --slug c-ran --from canary --priority high --tags tier1 "Canary c-ran #pts/1" >/dev/null
  agent-queue set c-ran lane_run=run-c-ran >/dev/null; agent-queue move c-ran running >/dev/null
  run "$FD" canary-close c-ran
  assert_success
  assert_equal "$(agent-queue show c-ran --json | jq -r '[.state, .status] | join(" ")')" 'done ok'
}

@test "canary-close: the ends that queue a run again are the canary profile's outside_ends, so an edit to the profile file alone changes them" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  stub fleet-bench '[ "$1 $2" = "canary verdict" ] || exit 2
echo pass'
  jq '.run_types.canary.outside_ends = ["limit"]' "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$SANDBOX/run-types.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json"
  FD="$REPO_ROOT/.local/bin/fleet-dispatch"
  for spec in "c-lim|limit" "c-prov|provider"; do
    IFS='|' read -r slug end <<<"$spec"
    agent-queue add --project game --slug "$slug" --from canary --priority high --tags tier1 "Canary $slug #pts/1" >/dev/null
    agent-queue set "$slug" "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
    agent-queue set "$slug" "end_reason=$end" >/dev/null
    run "$FD" canary-close "$slug"; assert_success
  done
  # limit is the one outside end left, so it is queued again; provider no longer is, so the verdict closes it.
  assert_equal "$(agent-queue show c-lim --json | jq -r '[.state, .end_reason] | join(" ")')" 'queued limit'
  assert_equal "$(agent-queue show c-prov --json | jq -r '[.state, .status] | join(" ")')" 'done ok'
}

@test "trainee_waiting fetches the patch a trainee run left on its fleet worker; a run here, or a worker with no patch, fetches nothing" {
  trainee_start_ready
  worker '2.0 16 1 50'
  # The worker's fleet-dispatch, over ssh, reads its own state dir, which is not this one's.
  stub fleet-dispatch "FLEET_DISPATCH_STATE=$(printf %q "$SANDBOX/remote") exec $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") \"\$@\""
  for s in t-one t-here; do
    [ "$s" = t-one ] || agent-queue add --project game --slug "$s" --priority high --tags tier1 "Fix the save title #pts/1" >/dev/null
    agent-queue set "$s" agent=paid model=glm trainee=paid:glm >/dev/null; agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
  done
  agent-queue set t-one host=razer-laptop >/dev/null
  # Negative control: the worker holds no patch yet, so neither row waits.
  run trainee_waiting
  assert_output ''
  mkdir -p "$SANDBOX/remote/trainee"
  printf 'abc123\n' > "$SANDBOX/remote/trainee/t-one.base"
  printf -- '--- a/menu.txt\n+++ b/menu.txt\n@@ -1 +1 @@\n-a\n+b\n' > "$SANDBOX/remote/trainee/t-one.patch"
  run trainee_waiting
  assert_equal "$(jq -r .slug <<<"$output")" t-one
  local d="$HOME/.local/state/agentctl/dispatch/trainee"
  assert_equal "$(cat "$d/t-one.base")" abc123
  assert_equal "$(cat "$d/t-one.patch")" "$(cat "$SANDBOX/remote/trainee/t-one.patch")"
  [ ! -e "$d/t-here.patch" ] || fail "a row run here fetched a patch"
}

@test "a direct run is the sandboxed run stamped direct:, then its landing outside the sandbox; a verdict with no promotion is a trainee run" {
  trainee_start_ready
  # Negative control: the verdict lists no direct pair, so the same start is a trainee run.
  START_VERDICT='{"lane":"sonnet","class":"fix/s","direct":[]}' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm
  assert_success
  assert_equal "$(qfield "$(qitem running t-one)" trainee)" paid:glm
  assert_called 'fleet-dispatch trainee-review t-one'
  agent-queue add --project game --slug d-one --priority high --tags tier1 "Fix the menu border #pts/3" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  START_VERDICT='{"lane":"sonnet","class":"fix/s","direct":["paid:glm"]}' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item d-one --harness paid --model glm
  assert_success
  f=$(qitem running d-one)
  assert_equal "$(qfield "$f" direct)" paid:glm
  assert_equal "$(qfield "$f" trainee)" ''
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log")
  [[ "$line" == *" srt --settings "*" </dev/null; fleet-dispatch direct-land d-one --rc \$?; tmux set-option -t \"\$TMUX_PANE\" @headless d-one 2>/dev/null; "* ]] || fail "no direct landing after the sandboxed run: $line"
  [[ "$line" != *"trainee-review"* ]] || fail "a direct run hands off to review: $line"
  assert_called 'model-lane log --item d-one --task Fix the menu border #pts/3 --lane trainee --by rule --picked glm --ran glm --harness paid --class fix/s'
}

@test "direct-land: the diff is committed, pushed, opened as a PR and landed by agent-land; a failed run, no diff, a hook or CI path, or a failed landing sends the row back on claude, and a merged one stays" {
  trainee_start_ready
  for s in d-one d-empty d-rc d-hook d-fail d-merged d-crit; do
    agent-queue add --project game --slug "$s" --priority high --tags tier1 "Fix the menu for $s #pts/3" >/dev/null
    agent-queue set "$s" agent=paid model=glm direct=paid:glm row=game:ar-9 >/dev/null; agent-queue move "$s" running >/dev/null
  done
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  git init -q --bare "$SANDBOX/origin.git"
  m="$SANDBOX/main" && git init -q -b main "$m" && printf 'a\n' > "$m/menu.txt"
  git -C "$m" add menu.txt && git -C "$m" commit -qm base && git -C "$m" remote add origin "$SANDBOX/origin.git" && git -C "$m" push -q origin main
  w="$SANDBOX/wt" && git -C "$m" worktree add -q -b game-d "$w" 2>/dev/null
  base=$(git -C "$w" rev-parse HEAD)
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ "$1 $2" != "pr create" ] || echo https://github.com/o/game/pull/77; [ "$1 $2" != "pr view" ] || echo "${PR_STATE:-OPEN}"'
  stub agent-land 'echo "agent-land $*" >> "$NOTES_FIXTURE/calls.log"; exit ${LAND_RC:-0}'
  land() { run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") direct-land $1"; }
  # No diff: the row goes back on claude, its direct: kept so no ladder run takes it again.
  land d-empty
  assert_success; assert_output --partial 'direct-land: d-empty is back in the queue, on claude: it left no diff'
  it=$(agent-queue show d-empty --json)
  assert_equal "$(jq -r '"\(.state) \(.agent) \(.direct)"' <<<"$it")" 'queued claude paid:glm'
  assert_not_called 'gh pr create'
  # A run that exited non-zero lands nothing, its diff dropped; nor does a diff on the repo's hooks or CI.
  printf 'half\n' > "$w/menu.txt"
  land "d-rc --rc 124"
  assert_success; assert_output --partial 'direct-land: d-rc is back in the queue, on claude: the run exited 124'
  assert_equal "$(git -C "$w" status --porcelain)" ''
  mkdir -p "$w/.githooks" && printf 'exit 0\n' > "$w/.githooks/pre-commit"
  land d-hook
  assert_success; assert_output --partial 'its diff touches hook or CI paths (.githooks/pre-commit)'
  assert_equal "$(git -C "$w" status --porcelain)" ''
  assert_not_called 'gh pr create'
  # A diff: committed on the worktree's branch, pushed, a PR with the item's lines, landed by agent-land.
  printf 'b\n' > "$w/menu.txt"; printf 'new\n' > "$w/title.txt"
  land d-one
  assert_success; assert_output --partial 'direct-land: d-one landed as #77, by paid:glm with no review'
  assert_equal "$(git -C "$SANDBOX/origin.git" log -1 --format=%s game-d)" 'Fix the menu for d-one'
  assert_equal "$(git -C "$SANDBOX/origin.git" show game-d:title.txt)" new
  assert_called 'gh pr create --head game-d --title Fix the menu for d-one --body'
  assert_called 'Direct run: paid:glm'
  assert_called 'Task: ar-9'
  assert_called 'agent-land 77 --item d-one --ran-checks'
  # A landing that fails: the PR is closed, the row goes back on claude, and the worktree is put back.
  w="$SANDBOX/wt2" && git -C "$m" worktree add -q -b game-f "$w" 2>/dev/null; printf 'c\n' > "$w/menu.txt"
  LAND_RC=1 land d-fail
  assert_success; assert_output --partial 'direct-land: d-fail is back in the queue, on claude: agent-land #77 failed'
  assert_called 'gh pr close 77 --delete-branch'
  assert_equal "$(jq -r '"\(.state) \(.agent)"' <<<"$(agent-queue show d-fail --json)")" 'queued claude'
  assert_equal "$(git -C "$w" rev-parse HEAD)" "$base"
  assert_equal "$(git -C "$w" status --porcelain)" ''
  # agent-land that failed after its merge: the work is in, so the PR stays and the row is not redone.
  w="$SANDBOX/wt3" && git -C "$m" worktree add -q -b game-m "$w" 2>/dev/null; printf 'm\n' > "$w/menu.txt"
  LAND_RC=1 PR_STATE=MERGED land d-merged
  assert_failure 1; assert_output --partial 'direct-land: #77 merged, but agent-land failed after it; d-merged stays running'
  assert_equal "$(jq -r .state <<<"$(agent-queue show d-merged --json)")" running
  # Critical work (agent-land exit 5) waits on its validate item: the PR stays open, the row in review.
  w="$SANDBOX/wt4" && git -C "$m" worktree add -q -b game-c "$w" 2>/dev/null; printf 'k\n' > "$w/menu.txt"
  : > "$NOTES_FIXTURE/calls.log"
  LAND_RC=5 land d-crit
  assert_success; assert_output --partial 'direct-land: #77 waits on a second agent'"'"'s review; d-crit is in review'
  assert_not_called 'gh pr close'
  assert_equal "$(jq -r .state <<<"$(agent-queue show d-crit --json)")" review
  # A row no direct run took, and one not running, are no run's tail.
  land t-one
  assert_failure 2; assert_output --partial 'direct-land: no direct run took t-one'
  land d-fail
  assert_failure 2; assert_output --partial 'direct-land: d-fail is queued, not running'
}
