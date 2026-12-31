#!/usr/bin/env bats
# fleet-dispatch, `start` of a stacked phase, the rollup of an item, and the briefs of handed-off and validate items.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.

load 'common'

# ar-3852: a phase whose dependency has an open PR starts in a worktree cut from that PR's head.
stacked_pair() {
  project game beta "$SANDBOX/repos/game"
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  # gh: `pr view 7 -R Org/game --json headRefOid -q .headRefOid` and the state read answer from the fixtures.
  gh_script 'case "$*" in *headRefOid*) cat "$NOTES_FIXTURE/pr7.head" ;; *state*) echo OPEN ;; esac'
  echo 0123456789abcdef0123456789abcdef01234567 > "$NOTES_FIXTURE/pr7.head"
  agent-queue add --project game --slug base --running "first phase"
  agent-queue set base open_pr=Org/game#7
  # Only a validate item stacks, on the PR it reviews (ar-7583); a plan phase waits for the merge (ar-10426).
  legacy review "after: base\ntags: validate\nreview_pr: Org/game#7" --project game "check(validate): base, Org/game#7"
  printf '# P\n' > "$SANDBOX/p.md"
  legacy second "after: base" --project game "Phase 2 of the plan $SANDBOX/p.md: second phase"
}

# --- rollup ---------------------------------------------------------------------------

# reject <harness> <model> <why> [days ago] -- one lane trainee run in model-lane's log that a review sent back;
# its id is its line number, since the log folds a run's copies by id
reject() {
  jq -nc --arg h "$1" --arg m "$2" --arg w "$3" --arg t "$(date -u -d "${4:-0} days ago" +%FT%T+00:00)" \
    --arg n "$(wc -l < "$DISPATCH_LANE_RUNS")" '{id: ("r" + $n), ts: $t, lane: "trainee", ran: $m, harness: $h, outcome: "redo", why: $w, item: "ar-x"}' >> "$DISPATCH_LANE_RUNS"
}

rollup_setup() {
  export DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
  : > "$DISPATCH_LANE_RUNS"
  export DISPATCH_LANE_EVENTS="$SANDBOX/demotions.jsonl"
  : > "$DISPATCH_LANE_EVENTS"
  : > "$NOTES_FIXTURE/rows.agent-runtime.agent"
}

# rcause <kind> <cause> -- the cause a rollup row of that kind and cause carries, as the rollup-trainee, rollup-ends and rollup-events ops give it
rcause() { printf 'cause:rollup:%s:%s origin:fleet-dispatch' "$1" "$(printf '%s' "$2" | sha1sum | cut -c1-12)"; }

# lane_event <lane> <event> <class> <candidate> [days ago] -- one line of model-lane's demotions.jsonl
lane_event() {
  jq -nc --arg l "$1" --arg e "$2" --arg c "$3" --arg h "$4" --arg t "$(date -u -d "${5:-0} days ago" +%FT%T+00:00)" \
    '{lane: $l, event: $e, ts: $t, why: "run abc: 2 of 4 rated items redo or failed, past 25%"} + (if $h == "" then {} else {class: $c, candidate: $h} end)' >> "$DISPATCH_LANE_EVENTS"
}

@test "start: a hand start takes the account room names, not the one pick would (ar-275)" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  # main is over its pace, bnb has room: pick (the stub prints nothing) would be main.
  acct main:pace bnb:ok:/acct/bnb
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/acct/bnb claude --model'
  assert_not_called 'env -u CLAUDE_CONFIG_DIR claude --model'
}

@test "start: a hand start with no account having room still goes ahead, on pick's account (ar-275)" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  acct main:pace bnb:pace:/acct/bnb
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'env -u CLAUDE_CONFIG_DIR'
  assert_called 'claude --model'
  assert_not_called 'CLAUDE_CONFIG_DIR=/acct/bnb'
  assert_output --partial "no account has room ("
}

@test "start: a hand start on room's main pick runs with the config dir unset (ar-275)" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  acct main:ok bnb:pace:/acct/bnb
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'env -u CLAUDE_CONFIG_DIR'
  assert_not_called 'CLAUDE_CONFIG_DIR=1'
  assert_not_called 'CLAUDE_CONFIG_DIR=/acct/bnb'
}

@test "start --item of a validate item stacked on the open PR it reviews cuts its worktree from that PR's head; a plan phase after the same item waits; no stack, no --base (ar-3852, ar-10426)" {
  stacked_pair
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item review
  assert_success
  assert_called "new --base 0123456789abcdef0123456789abcdef01234567 --server lab --detach -c $SANDBOX/repos/game"
  assert_output --partial "stacked on base's open PR Org/game#7"
  # A plan phase after base waits for base to merge: no worktree is cut from the open PR (ar-10426).
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item second
  assert_failure
  assert_output --partial "second waits on after base"
  assert_not_called 'wt new'
  # NEGATIVE CONTROL: an item with no dependency gets no --base.
  agent-queue add --project game --slug plain "plain"
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item plain
  assert_success
  run grep -c -e '--base' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# 2026-12-08: an item the lease holder started recorded no host:, so the next holder read it as its own run, failed
# razer-laptop's live plesa-wlak-me-through-expressive-p16 and found no transcript to name its end by.
@test "start --item here records this machine as host: when the roster lists it, so the next lease holder reads the run as this peer's; off the roster, none" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'echo "game-agent-1"'
  sandbox_fleet --self
  agent-queue add --project game --slug here "work here" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item here
  assert_success
  assert_equal "$(qfield "$(qitem running here)" host)" state
  # NEGATIVE CONTROL: a machine the roster does not list records none, since reap reads an unlisted host as gone.
  sandbox_fleet
  stub wt 'echo "game-agent-2"'
  agent-queue add --project game --slug offroster "work here too" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item offroster
  assert_success
  assert_equal "$(qfield "$(qitem running offroster)" host)" ''
}

# ar-2940: validate-ask-du3ev0 (agent-runtime) stacked on home-config#1666 was cut in its project's repo, where the
# head is no commit, and failed every pass; since ar-5124 a phase on such a PR holds instead.
@test "start --item of a validate item stacked on another repo's open PR cuts its worktree in that PR's repo (ar-2940)" {
  stacked_pair
  project tools alpha "$SANDBOX/repos/tools"
  # Real checkouts: store stack-base tells repos apart by their git common dir, and moves nothing it cannot read.
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/tools"
  git init -q "$SANDBOX/repos/game"; git init -q "$SANDBOX/repos/tools"
  git -C "$SANDBOX/repos/tools" remote add origin git@github.com:Org/tools.git
  agent-queue set base open_pr=Org/tools#7
  # A validate item stacks only on the PR it reviews (review_pr:), never on its author's open PR (ar-7583).
  legacy validate-base "after: base\ntags: validate\nreview_pr: Org/tools#7" --project game "check(validate): base, Org/tools#7"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "tools-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item validate-base
  assert_success
  assert_called "new --base 0123456789abcdef0123456789abcdef01234567 --server lab --detach -c $SANDBOX/repos/tools"
  assert_output --partial "in $SANDBOX/repos/tools, that PR's repo"
  # NEGATIVE CONTROL: a phase on the same PR is not stacked (ar-5124): it waits, and no worktree is cut.
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item second
  assert_failure
  assert_output --partial "waits on after base"
  run grep -c -e "repos/tools" "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-9037: validate-ar-8622-27e53e17 (agent-runtime) stacked on unity-core-harness#49, which no machine has cloned, was
# cut in ~/.dotfiles, where wt found no such commit, and failed every pass.
@test "start --item of an item stacked on a PR of a repo with no checkout here refuses it and cuts nothing (ar-9037)" {
  stacked_pair
  mkdir -p "$SANDBOX/repos/game"; git init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin git@github.com:Org/game.git
  agent-queue set base open_pr=Org/harness#7
  legacy validate-base "after: base\ntags: validate\nreview_pr: Org/harness#7" --project game "check(validate): base, Org/harness#7"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item validate-base
  assert_failure
  assert_output --partial "this machine has no checkout of Org/harness to cut its worktree in; it stays queued"
  assert_not_called 'wt new'
  [ -n "$(qitem queued validate-base)" ] || fail "validate-base left the queue"
  # NEGATIVE CONTROL: stacked on a PR of its project's own repo, it is cut in that checkout from the PR head.
  agent-queue set base open_pr=Org/game#7
  legacy validate-own "after: base\ntags: validate\nreview_pr: Org/game#7" --project game "check(validate): base, Org/game#7"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item validate-own
  assert_success
  assert_called "new --base 0123456789abcdef0123456789abcdef01234567 --server lab --detach -c $SANDBOX/repos/game"
}

# ar-12596: validate-ucp-4712-514b5798 and validate-ar-12410-8917a81a waited on the lease holder's slots at load 5,
# since start refused --host for any stacked item, while a worker sat idle.
@test "start --item --host of a validate item stacked on its own repo's PR cuts the worker's worktree from the PR head; on another repo's PR it refuses (ar-12596)" {
  stacked_pair
  # A real checkout whose remote names the PR's repo: the worker holds it at the same path (its roster).
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/tools"
  git init -q "$SANDBOX/repos/game"; git init -q "$SANDBOX/repos/tools"
  git -C "$SANDBOX/repos/game" remote add origin git@github.com:Org/game.git
  worker '2.0 16 1 50'
  START_ORIGIN=run START_VERDICT='' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item review --host razer-laptop
  assert_success
  assert_called "wt new --host razer-laptop --base 0123456789abcdef0123456789abcdef01234567 --server lab --detach -c $SANDBOX/repos/game"
  assert_output --partial "stacked on base's open PR Org/game#7, so its worktree is cut from 0123456789ab on razer-laptop"
  # NEGATIVE CONTROL: stacked on another repo's PR, which the worker is not known to hold, it is refused and stays queued.
  project tools alpha "$SANDBOX/repos/tools"
  git -C "$SANDBOX/repos/tools" remote add origin git@github.com:Org/tools.git
  agent-queue set base open_pr=Org/tools#7
  legacy validate-tools "after: base\ntags: validate\nreview_pr: Org/tools#7" --project game "check(validate): base, Org/tools#7"
  : > "$NOTES_FIXTURE/calls.log"
  START_ORIGIN=run START_VERDICT='' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item validate-tools --host razer-laptop
  assert_failure
  assert_output --partial "of another repo than $SANDBOX/repos/game, the one checkout razer-laptop is known to hold for it; start it without --host"
  assert_not_called 'wt new'
  [ -n "$(qitem queued validate-tools)" ] || fail "validate-tools left the queue"
}

@test "start --item of a stacked validate item whose PR head cannot be read starts nothing and stays queued (ar-3852)" {
  stacked_pair
  gh_script 'case "$*" in *headRefOid*) exit 1 ;; *state*) echo OPEN ;; esac'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item review
  assert_failure
  assert_output --partial "could not read the head of Org/game#7"
  assert_not_called 'wt new'
  [ -n "$(qitem queued review)" ] || fail "review left the queue"
}

@test "rollup: three no-diff-or-marker rejects on one pair file one row naming the pair, and the old 'left no diff' text counts as the same cause; the next night files none" {
  rollup_setup
  reject nim glm 'nim:glm left no diff'
  for i in 1 2; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  # an approved run and another lane's reject are no rejects of a trainee
  jq -nc '{ts: "2099-01-01T00:00:00+00:00", lane: "trainee", ran: "glm", harness: "nim", outcome: "ok"}' >> "$DISPATCH_LANE_RUNS"
  jq -nc '{ts: "2099-01-01T00:00:00+00:00", lane: "sonnet", ran: "sonnet", outcome: "redo", why: "x left no diff"}' >> "$DISPATCH_LANE_RUNS"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(trainee): nim:glm runs keep stopping with no diff or marker (3 since'
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -F "add --why minor-fault fix(trainee): nim:glm runs keep stopping with no diff or marker #size/s #of/ar-4724 #low --origin fleet-dispatch --$(rcause trainee 'keep stopping with no diff or marker' | sed 's/:/ /; s/ origin.*//') --detail 3 trainee rejects since" "$NOTES_FIXTURE/calls.log"
  assert_success
  assert_output --partial 'nim:glm 3. Fix it in how nim:glm runs, or drop the pair'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output 'rollup: no new cause since '"$(date -u -d '7 days ago' +%F)"
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "rollup: a trainee reject the union merge doubled beside its later ok rating counts by the newest, so it files nothing" {
  rollup_setup
  for i in 1 2 3; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  # each run was re-rated ok on another clone; ~/.agent's union merge kept the old redo copy beside it
  printf '%s\n' "$(jq -c '. + {outcome: "ok", rated: "2099-01-01T00:00:00+00:00"}' "$DISPATCH_LANE_RUNS")" >> "$DISPATCH_LANE_RUNS"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output 'rollup: no new cause since '"$(date -u -d '7 days ago' +%F)"
  assert_not_called 'ptask agent-runtime --owner agent add'
}

@test "rollup: two rejects of a cause, or three older than the window, file nothing" {
  rollup_setup
  for i in 1 2; do reject nim minimax "nim:minimax's session ended on a provider refusal or error (end provider: a rate limit), with no diff"; done
  for i in 1 2 3; do reject agy flash 'agy:flash stopped with no diff and no .no-diff marker (session end: not found)' 9; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output 'under the bar (2 of 3): fix(trainee): nim:minimax runs keep ending on end provider (nim:minimax 2)'
  assert_not_called 'ptask agent-runtime --owner agent add'
}

@test "rollup: a diff refused for the file it touched is one cause whichever file it was (ar-5117)" {
  rollup_setup
  tail="which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it"
  reject agy flash "agy:flash's its diff touches .local/bin/fleet-bench.py, $tail"
  reject agy flash "agy:flash's its diff touches src/main.rs, $tail"
  reject agy flash "agy:flash's its diff touches package.json, $tail"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(trainee): agy:flash runs touch a file the sandbox cannot build (3 since'
}

@test "rollup: a cause on two pairs names the harnesses, and an open row with its cause is joined, not twinned" {
  rollup_setup
  why=" session ended on a provider refusal or error (end provider: a rate limit), with no diff"
  reject nim minimax "nim:minimax's$why"; reject nim minimax "nim:minimax's$why"; reject ocfree beam "ocfree:beam's$why"
  row agent-runtime agent ar-9 "- [ ] fix(trainee): trainee runs keep ending on end provider #low <!-- id:ar-9 $(rcause trainee 'keep ending on end provider') -->"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'joined ar-9: fix(trainee): trainee runs keep ending on end provider (3 since'
  assert_output --partial 'nim:minimax 2, ocfree:beam 1)'
  assert_not_called 'ptask agent-runtime --owner agent add'
  # with no open row it files one, and says which harnesses to look in
  : > "$NOTES_FIXTURE/rows.agent-runtime.agent"; rm -f "$FLEET_DISPATCH_DIR/rollup.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_output --partial 'filed: fix(trainee): trainee runs keep ending on end provider'
  run grep -F 'Fix it in the harness or source (nim, ocfree): more than one model hits it.' "$NOTES_FIXTURE/calls.log"
  assert_success
}

@test "rollup: a board it cannot read files nothing and fails; --dry files nothing and stamps nothing" {
  rollup_setup
  for i in 1 2 3; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup --dry
  assert_success
  assert_output --partial 'would file: fix(trainee): nim:glm runs keep stopping with no diff or marker (3 since'
  [ ! -e "$FLEET_DISPATCH_DIR/rollup.tsv" ] || fail "--dry stamped a title"
  stub notes 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_failure
  assert_output --partial 'cannot read the agent-runtime board, so no row is filed'
}

@test "rollup: a cause that spreads keeps its pair's row; a run with no reason counts; a torn line is skipped" {
  rollup_setup
  for i in 1 2 3; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  printf '{"ts": "2099-01-01T00:00:00+00:00", "lane": "trai\n' >> "$DISPATCH_LANE_RUNS"
  for i in 1 2 3; do
    jq -nc --arg t "$(date -u +%FT%T+00:00)" '{ts: $t, lane: "trainee", ran: "minimax", harness: "nim", outcome: "failed"}' >> "$DISPATCH_LANE_RUNS"
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(trainee): nim:glm runs keep stopping with no diff or marker (3 since'
  assert_output --partial 'filed: fix(trainee): nim:minimax runs end with no reason recorded (3 since'
  run grep -F -- '--detail e.g. no reason recorded (outcome failed)' "$NOTES_FIXTURE/calls.log"
  assert_success
  run cut -f1 "$FLEET_DISPATCH_DIR/rollup.tsv"
  assert_output --partial 'keep stopping with no diff or marker'
  # the no-diff cause spreads to a second pair: the open row naming nim:glm is joined by its cause, not twinned by a "trainee runs" one;
  # a row whose cause has no event left in the window retires (P6), and one with no cause is no rollup row of this pass's
  row agent-runtime agent ar-8 "- [ ] fix(trainee): nim:glm runs keep stopping behind a lock #low <!-- id:ar-8 $(rcause trainee 'keep stopping behind a lock') -->"
  row agent-runtime agent ar-6 '- [ ] fix(trainee): nim:old runs keep stopping behind a lock #low <!-- id:ar-6 -->'
  row agent-runtime agent ar-7 "- [ ] fix(trainee): nim:glm runs keep stopping with no diff or marker #low <!-- id:ar-7 $(rcause trainee 'keep stopping with no diff or marker') -->"
  for i in 1 2 3; do reject agy flash "agy:flash stopped with no diff and no .no-diff marker (session end: not found)" -1; done   # dated tomorrow: newer than the stamp, whatever second it lands in
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output 'joined ar-7: fix(trainee): trainee runs keep stopping with no diff or marker (3 since '"$(date -u -d '7 days ago' +%F)"': agy:flash 3)'
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  rows="$NOTES_FIXTURE/rows.agent-runtime.agent"
  grep -q -- '- \[x\].*id:ar-8 ' "$rows" || fail "the row of a cause with no event left stayed open"
  grep -q -- '- \[ \].*id:ar-7 ' "$rows" || fail "the joined row was retired"
  grep -q -- '- \[ \].*id:ar-6 ' "$rows" || fail "a row with no cause was retired"
  # NEGATIVE CONTROL: a pass with an input it cannot read retires nothing
  row agent-runtime agent ar-4 "- [ ] fix(trainee): nim:glm runs keep stopping on a gone cause #low <!-- id:ar-4 $(rcause trainee 'keep stopping on a gone cause') -->"
  stub agent-queue 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_failure
  grep -q -- '- \[ \].*id:ar-4 ' "$rows" || fail "a pass with an unread input retired a row"
}

@test "rollup: under agentctl each pass declares its outcome (WORKED filed, NOOP quiet, FAILED unread board); --dry declares none" {
  rollup_setup
  export AGENTCTL_NAME=rollup
  out="$AGENTCTL_STATE_DIR/rollup/last-outcome"
  for i in 1 2 3; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup --dry
  assert_success
  [ ! -e "$out" ] || fail "--dry declared $(cat "$out")"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  [ "$(cat "$out")" = WORKED ] || fail "filing pass: $(cat "$out")"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  [ "$(cat "$out")" = NOOP ] || fail "quiet pass: $(cat "$out")"
  # a fresh log, so these rejects are not read as counted by the stamp written in the same second
  rollup_setup; rm -f "$FLEET_DISPATCH_DIR/rollup.tsv"
  for i in 1 2; do reject nim beam 'nim:beam stopped with no diff and no .no-diff marker (session end: stopped)'; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'under the bar (2 of 3)'
  [ "$(cat "$out")" = NOOP ] || fail "under the bar: $(cat "$out")"
  reject nim beam 'nim:beam stopped with no diff and no .no-diff marker (session end: stopped)'
  stub notes 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_failure
  [ "$(cat "$out")" = FAILED ] || fail "unread board: $(cat "$out")"
}

@test "rollup: a row the board's daily cap holds (notes exit 6) is no FAILED pass and is filed again the next night (ar-2940)" {
  rollup_setup
  export AGENTCTL_NAME=rollup
  out="$AGENTCTL_STATE_DIR/rollup/last-outcome"
  for i in 1 2 3; do reject nim glm 'nim:glm stopped with no diff and no .no-diff marker (session end: stopped)'; done
  echo 6 > "$NOTES_FIXTURE/refuse.agent-runtime"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial "held by the agent-runtime board's daily cap, filed again next night: fix(trainee): nim:glm runs keep stopping with no diff or marker"
  [ "$(cat "$out")" = NOOP ] || fail "capped pass: $(cat "$out")"
  run grep -c 'keep stopping with no diff or marker' "$FLEET_DISPATCH_DIR/rollup.tsv"
  assert_output 0
  # the next night the cap has room: the same cause files its row
  rm -f "$NOTES_FIXTURE/refuse.agent-runtime"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(trainee): nim:glm runs keep stopping with no diff or marker (3 since'
  [ "$(cat "$out")" = WORKED ] || fail "filing pass: $(cat "$out")"
  # any other refusal still fails the pass
  rollup_setup; rm -f "$FLEET_DISPATCH_DIR/rollup.tsv"
  for i in 1 2 3; do reject nim beam 'nim:beam stopped with no diff and no .no-diff marker (session end: stopped)'; done
  touch "$NOTES_FIXTURE/refuse.agent-runtime"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_failure
  assert_output --partial 'board refused fix(trainee): nim:beam runs keep stopping with no diff or marker (notes exit 1)'
  [ "$(cat "$out")" = FAILED ] || fail "refused pass: $(cat "$out")"
}

@test "rollup: three failed items on any harness, Claude included, file one fix(runs) row under the plan epic; a landed, unrated or cancelled one is no non-landing" {
  rollup_setup
  for i in 1 2 3; do
    agent-queue add --project agent-runtime --slug nl-$i "non-landing $i" >/dev/null
    agent-queue move nl-$i done --status failed --end stopped >/dev/null
  done
  agent-queue add --project agent-runtime --slug lim-1 "limit" >/dev/null
  agent-queue move lim-1 done --status failed --end limit >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(runs): claude:'
  assert_output --partial 'runs end on stopped (3 since'
  refute_output --partial 'end on limit'
  run grep -F 'fix(runs): ' "$NOTES_FIXTURE/calls.log"
  assert_output --partial '#size/s #of/ar-4724 #low'
  assert_output --partial 'Fix it in why claude:'
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_output 'rollup: no new cause since '"$(date -u -d '7 days ago' +%F)"
}

# ar-11268: three script jobs (deploy steps, a release cut) closed failed by fleet-dispatch's job reap, with no
# --end, filed "runs end on stopped" for claude:-. A job runs no model, and one whose runner sets JOB_FAIL=session
# opens its own session when it fails; a job whose runner does not still counts.
@test "rollup: three failed jobs of a JOB_FAIL=session runner file no fix(runs) row; three of another runner, or three failed sessions, do" {
  rollup_setup
  mkdir -p "$SANDBOX/agents"
  printf 'NAME=deploy-step\nKIND=oneshot\nEFFECT=none\nJOB_FAIL=session\n' > "$SANDBOX/agents/deploy-step.conf"
  export AGENTCTL_CONF_DIR="$SANDBOX/agents"
  for i in 1 2 3; do
    agent-queue add --project agent-runtime --mode job --run "deploy-step job-$i" --slug job-$i >/dev/null
    agent-queue move job-$i done --status failed --why "runner deploy-step ended FAILED" >/dev/null
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  refute_output --partial 'fix(runs)'
  run grep -F 'fix(runs): ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # NEGATIVE CONTROL: the same jobs once their runner files no session are a cause.
  sed -i '/^JOB_FAIL=/d' "$SANDBOX/agents/deploy-step.conf"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup --dry
  assert_success
  assert_output --partial 'runs end on failed (3 since'
  # NEGATIVE CONTROL: three failed closes from model sessions are a cause.
  printf 'JOB_FAIL=session\n' >> "$SANDBOX/agents/deploy-step.conf"
  for i in 1 2 3; do
    agent-queue add --project agent-runtime --slug s-$i "session $i" >/dev/null
    agent-queue move s-$i done --status failed --why "the gate stayed red" >/dev/null
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'runs end on failed (3 since'
}

@test "rollup: a model-lane demote or retire files one row on its first night, joins the open row after, and a promote after it files none" {
  rollup_setup
  lane_event opus demoted fix/m claude:sonnet 1
  lane_event trainee retired - nim:glm 1
  lane_event opus demoted chore/s claude:sonnet 3; lane_event opus promoted chore/s claude:sonnet 2
  lane_event trainee retired - nim:old 3; lane_event trainee retrial - nim:old 2   # back on the roster
  lane_event trainee demoted feat/s nim:back 1   # a promoted class sent back to review: a page, no row
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'filed: fix(model-lane): claude:sonnet left lane opus for fix/m (1 since'
  assert_output --partial 'filed: fix(model-lane): nim:glm left the trainee roster (1 since'
  refute_output --partial 'chore/s'
  refute_output --partial 'nim:old'
  refute_output --partial 'nim:back'
  run grep -F "Undo: model-lane promote opus --class 'fix/m' --candidate claude:sonnet" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -F 'Undo: model-lane promote trainee --class - --candidate nim:glm' "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  # the next night, and a later event while the row is open: joined, not twinned
  row agent-runtime agent ar-5 '- [x] fix(model-lane): nim:glm left the trainee roster #low <!-- id:ar-5 -->'
  row agent-runtime agent ar-6 "- [ ] fix(model-lane): claude:sonnet left lane opus for fix/m #low <!-- id:ar-6 $(rcause lane 'claude:sonnet left lane opus for fix/m') -->"
  lane_event trainee retired - nim:glm -1   # retired again after its row closed: a new row, not a join of the closed one
  lane_event opus demoted fix/m claude:sonnet -1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" rollup
  assert_success
  assert_output --partial 'joined ar-6: fix(model-lane): claude:sonnet left lane opus for fix/m'
  assert_output --partial 'filed: fix(model-lane): nim:glm left the trainee roster'
  run grep -c '^notes ptask agent-runtime --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 3
}

@test "the brief of an item a run handed off names its note first, then its salvage branch; one never handed off names none (ar-2777)" {
  started_item fix-menu lab:game-agent-1
  run item_brief "$(agent-queue show fix-menu --json)"
  refute_output --partial 'handed it to this fresh session'
  f="$(qitem running fix-menu)"
  sed -i 's|^slug: .*|&\nhandoff: /home/u/.claude/plans/fix-menu.md\nhandoffs: 1\nsalvage: feat/menu@abc123|' "$f"
  run item_brief "$(agent-queue show fix-menu --json)"
  assert_output --partial 'An earlier run of this item handed it to this fresh session to keep context small (agent-queue handoff): read /home/u/.claude/plans/fix-menu.md first.'
  assert_output --partial 'left its unfinished work on branch feat/menu at abc123 on origin'
  [[ "$output" == *"read /home/u/.claude/plans/fix-menu.md first"*"left its unfinished work on branch feat/menu"* ]] || fail "the note is not named before the salvage branch"
}

@test "the brief of an item agent-land handed off awaiting its PR names the note and the landing to re-run, on a land and a fix-ci start alike (ar-6496)" {
  started_item fix-menu lab:game-agent-1
  f="$(qitem running fix-menu)"
  sed -i 's|^slug: .*|&\nhandoff: /home/u/.agent/handoffs/fix-menu-land-42.md\nhandoffs: 1\nawaiting: o/r#42\npr: o/r#42|' "$f"
  for owner in land fix; do
    run item_brief "$(agent-queue show fix-menu --json | jq -c --arg o "$owner" '. + {pr_owner: $o, ($o + "_tries"): 1}')"
    assert_output --partial 'ended its wait on the checks of o/r#42 before the prompt cache lapsed (agent-queue handoff --await): read /home/u/.agent/handoffs/fix-menu-land-42.md first'
    refute_output --partial 'handed it to this fresh session'
  done
  # NEGATIVE CONTROL: a plain handoff's note (no awaiting: line) is not a lander's plan, and its stale handoff: line stays out.
  sed -i '/^awaiting:/d' "$f"
  run item_brief "$(agent-queue show fix-menu --json | jq -c '. + {pr_owner: "land", land_tries: 1}')"
  refute_output --partial 'handed it to this fresh session'
  refute_output --partial 'ended its wait on the checks'
}

# vbrief [--forgejo <host/owner/repo>] [--partial] -- the brief fleet-dispatch validate files for fix-crash's o/game#12, each
# call at a head of its own (a live review item for one head is not filed twice)
vbrief() {
  echo >> "$SANDBOX/vbrief.n"
  local h; h=$(printf '%08x0123' "$(wc -l < "$SANDBOX/vbrief.n")")
  "$REPO_ROOT/.local/bin/fleet-dispatch" validate fix-crash --pr o/game#12 --head "$h" --why critical "$@" 2>/dev/null || return
  agent-queue show "validate-fix-crash-${h:0:8}" --json | jq -r .task
}

# ar-5334: ar-5237's validate session landed #3444 with no --plan/--phase, so the author's plan box stayed open.
@test "a validate brief lands an author holding one open plan phase with that phase's --plan and --phase" {
  started_item fix-crash lab:game-agent-9 run
  cat > "$SANDBOX/plan.md" <<'EOF'
# p

## Phases

- [x] P1 first
- [ ] P2 the user's fix (after 1)
- [ ] P3 last
EOF
  agent-queue set fix-crash "plan=$SANDBOX/plan.md" phases=2 >/dev/null
  run vbrief
  assert_output --partial "agent-land 12 --repo o/game --item fix-crash --plan $SANDBOX/plan.md --phase 'P2 the user'\\''s fix (after 1)'"
  # NEGATIVE CONTROL: an author holding two phases, or none, gets the bare landing.
  agent-queue set fix-crash phases='2 3' >/dev/null
  run vbrief
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --verdict <pass|fail>'
}

# ar-8740: a PR of a split item (another open PR names the item) lands --partial, so its validate brief must too.
@test "a validate brief for a partial PR of a split item lands it with agent-land --partial" {
  started_item fix-crash lab:game-agent-9 run
  run vbrief --partial
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --partial --verdict <pass|fail>'
  run vbrief --forgejo git.example/o/game --partial
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --partial --verdict <pass|fail>'
  # agent-land refuses --partial beside --plan/--phase, so an author holding one open phase gets neither on a partial brief.
  printf '# p\n\n## Phases\n\n- [ ] P1 only\n' > "$SANDBOX/plan.md"
  agent-queue set fix-crash "plan=$SANDBOX/plan.md" phases=1 >/dev/null
  run vbrief --partial
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --partial --verdict <pass|fail>'
  refute_output --partial '--phase'
  # NEGATIVE CONTROL: the same author on a full landing keeps its plan and phase.
  run vbrief
  assert_output --partial "--item fix-crash --plan $SANDBOX/plan.md --phase 'P1 only' --verdict"
  agent-queue set fix-crash plan= phases= >/dev/null
  # NEGATIVE CONTROL: no 7th arg, or any other word, is the full landing.
  run vbrief
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --verdict <pass|fail>'
  refute_output --partial 'item fix-crash --partial'
}

# validate-ar-6542-8475223e read .dotfiles-private#5 with gh, which is the GitHub mirror's old #5, and failed a right PR.
@test "a validate brief for a Forgejo PR reads it with git and the Forgejo API, never gh" {
  started_item fix-crash lab:game-agent-9 run
  run vbrief --forgejo git.example/o/game
  assert_output --partial 'This PR is on Forgejo (git.example/o/game), not GitHub'
  assert_output --partial 'git fetch <remote> pull/12/head && git checkout --detach FETCH_HEAD'
  assert_output --partial 'https://git.example/api/v1/repos/o/game/pulls/12'
  # The token reaches curl on its stdin, never its argv, where ps shows it.
  assert_output --partial '| curl -s -K - https://git.example/'
  refute_output --partial 'curl -s -H'
  assert_output --partial 'base: .base.ref'
  refute_output --partial 'gh pr '
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash --verdict <pass|fail>'
  # NEGATIVE CONTROL: a GitHub PR keeps the gh steps.
  run vbrief
  assert_output --partial 'gh pr checkout 12 -R o/game --detach'
  refute_output --partial 'Forgejo'
}

@test "start never runs a validate item as its author: no author item, itself, the author's conversation or session (ar-1689)" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  sed -i 's/^---$/sessions: abc-123\n---/' "$(qitem running fix-crash)"
  # vq <slug> <after> -> a queued validate item
  vq() { started_item "$1" '' '' '' auto:validate queued; sed -i "s/^---\$/tags: validate\n${2:+after: $2\n}---/" "$(qitem queued "$1")"; }
  vq validate-none ''
  run start_session --item validate-none
  assert_failure 2
  assert_output --partial 'validate-none is a validate item whose after: names no author item but itself'
  vq validate-self validate-self
  run start_session --item validate-self
  assert_failure 2
  assert_output --partial 'validate-self is a validate item whose after: names no author item but itself'
  vq validate-fix-crash-01234567 fix-crash
  run start_session --server default --session s9 --cwd "$SANDBOX/repos/game" --resume abc-123 --item validate-fix-crash-01234567
  assert_failure 2
  assert_output --partial 'validates fix-crash, which conversation abc-123 worked: a second agent validates it, never its author'
  run start_session --server lab --session game-agent-9 --cwd "$SANDBOX/repos/game" --resume other-1 --item validate-fix-crash-01234567
  assert_failure 2
  assert_output --partial 'validates fix-crash, whose session is lab:game-agent-9'
  # A fresh start is a new conversation: the check passes it on (here to the after: hold).
  run start_session --item validate-fix-crash-01234567
  refute_output --partial 'never its author'
  assert_not_called 'claude --resume abc-123'
}

# ar-3645: an item on a PR that already merged is that work done; a session started on it finds nothing to do.
# ar-12298: a bare close here skipped agent-land's finish, so the merged PR's After deploy: steps were never filed.
@test "start hands a queued item whose recorded PR already merged to a headless agent-land and starts no session; an open PR starts as before" {
  pr_item MERGED
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  agent-queue add --project game --slug land-12 --pr o/game#13 "land PR 13" >/dev/null
  agent-queue add --project game --slug land-14 --pr o/game#14 "land PR 14" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-12
  assert_failure 4
  grep -qF 'queue item land-12: PR o/game#13 green at' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the headless landing"
  grep -q '^systemd-run --user --unit fleet-land-land-12 .*agent-land 13 --repo o/game --item land-12$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for land-12"
  assert_equal "$(agent-queue show land-12 --json | jq -r '[.state, (.headless_land | split(" ") | .[0])] | join("|")')" "queued|$OID"
  assert_not_called 'wt new'
  ! grep -q '^claude ' "$NOTES_FIXTURE/calls.log" || fail "a session started"  # the agent-land unit's PATH may name a claude dir
  # negative control: the same item with its PR open is not closed
  printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-14
  refute_output --partial 'already merged'
  ! compgen -G "$AGENT_QUEUE_DIR/done/*/*-land-14.md" >/dev/null || fail "an item on an open PR was closed"
  # a validate item reviews its author's PR: a merged PR does not close it unread
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  agent-queue add --project game --slug val-1 --tags validate --after land-12 --pr o/game#15 "validate PR 15" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item val-1
  refute_output --partial 'already merged'
  ! compgen -G "$AGENT_QUEUE_DIR/done/*/*-val-1.md" >/dev/null || fail "a validate item was closed by its author's merged PR"
}

# ar-10647: p158's #6342 merged as a partial at a3f450f1, and two starts briefed a land try "in conflict at 6df3beb69c"
# from the land_tries stamped while it was open: the partial's close is refused, so the start goes on.
@test "start on a partial whose PR merged keeps merged:, drops its stale land try and briefs no conflict (ar-10647)" {
  pr_item MERGED
  agent-queue add --project game --slug split-1 --pr o/game#13 "land the split" >/dev/null
  agent-queue set split-1 "merged=$OID" partial=yes pr_owner=land "land_tries=1 6df3beb69cfa4fa6cfd3aa55eba2545393a0ca30 conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item split-1
  refute_output --partial 'already merged; closed done'
  it=$(agent-queue show split-1 --json)
  assert_equal "$(jq -r '[.merged // "", .pr_owner // "", .land_tries // ""] | join("|")' <<<"$it")" "$OID||"
  run item_brief "$it"
  refute_output --partial 'in conflict'
  refute_output --partial '6df3beb69c'
  grep -qF 'start: queue item split-1: its PR o/game#13 merged but it does not close yet' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the dropped land try"
  # A fix try goes the same way; pr_owner: human (a legal-pr or auth-pr item's) stays.
  agent-queue add --project game --slug split-3 --pr o/game#16 "land the legal split" >/dev/null
  agent-queue set split-3 "merged=$OID" partial=yes pr_owner=human "fix_tries=1 6df3beb69cfa4fa6cfd3aa55eba2545393a0ca30" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item split-3
  assert_equal "$(agent-queue show split-3 --json | jq -r '[.merged // "", .pr_owner // "", .fix_tries // ""] | join("|")')" "$OID|human|"
  # NEGATIVE CONTROL: the same stamp on an open PR is a land try, briefed in conflict at its head.
  printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.state"
  agent-queue add --project game --slug split-2 --pr o/game#14 "land the open one" >/dev/null
  agent-queue set split-2 pr_owner=land "land_tries=1 6df3beb69cfa4fa6cfd3aa55eba2545393a0ca30 conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item split-2
  assert_equal "$(agent-queue show split-2 --json | jq -r '.pr_owner // ""')" land
  run item_brief "$(agent-queue show split-2 --json)"
  assert_output --partial 'in conflict with its base at 6df3beb69cfa'
}

# ar-11355: a partial handed off --await lists its open PR in open_pr: alone, so pr: reads MERGED while that PR is open.
@test "start on a partial whose open PR is in open_pr: alone keeps its land try and briefs that PR (ar-11355)" {
  local head=6df3beb69cfa4fa6cfd3aa55eba2545393a0ca30
  pr_item MERGED
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ -s "$NOTES_FIXTURE/pr.$3" ] || exit 1; cat "$NOTES_FIXTURE/pr.$3"'
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.13"
  printf 'OPEN - %s FAIL\n' "$head" > "$NOTES_FIXTURE/pr.14"
  agent-queue add --project game --slug split-4 --pr o/game#13 "land the rest" >/dev/null
  agent-queue set split-4 "merged=$OID" partial=yes open_pr=o/game#14 own_pr=o/game#14 pr_owner=land "land_tries=1 $head conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item split-4
  refute_output --partial 'already merged; closed done'
  it=$(agent-queue show split-4 --json)
  # NEGATIVE CONTROL: reading pr: alone, start took #13's merge for #14's and this read "||o/game#13|$OID".
  assert_equal "$(jq -r '[.pr_owner // "", .land_tries // "", .pr, .merged // ""] | join("|")' <<<"$it")" "land|1 $head conflict|o/game#13|$OID"
  run item_brief "$it"
  assert_output --partial 'in conflict with its base at 6df3beb69cfa'
  assert_output --partial 'o/game#14'
  # With the open_pr: PR merged too, the try is stale and goes, as ar-10647's does.
  printf 'MERGED %s\n' "$OID" | tee "$NOTES_FIXTURE/pr.15" > "$NOTES_FIXTURE/pr.16"
  agent-queue add --project game --slug split-5 --pr o/game#15 "land the rest again" >/dev/null
  agent-queue set split-5 "merged=$OID" partial=yes open_pr=o/game#16 own_pr=o/game#16 pr_owner=land "land_tries=1 $head conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item split-5
  assert_equal "$(agent-queue show split-5 --json | jq -r '[.pr_owner // "", .land_tries // "", .pr, .merged // ""] | join("|")')" "||o/game#15|$OID"
}

@test "start: a merged red watch item whose close finds the Sentinel lock busy waits REAP_WATCH_WAIT_S, not 600 s, stays queued and starts no session" {
  pr_item MERGED
  agent-queue add --project game --slug land-12 --pr o/game#13 --tags "red watch" "check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  # A Forgejo PR: agent-land takes only GitHub's, so dispatch closes this one itself (ar-12298).
  stub forge-pr "[ \"\$1\" = ref-forge ] || exec '$REPO_ROOT/.local/bin/forge-pr' \"\$@\"; echo git.example/o/game"
  stub watch-companion-loop 'echo "wait=${SENTINEL_LOCK_WAIT:-unset}" >> "$NOTES_FIXTURE/watch.waits"; exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 75 > "$NOTES_FIXTURE/watch.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-12
  assert_failure 4
  assert_equal "$(cat "$NOTES_FIXTURE/watch.waits")" 'wait=30'
  assert_output --partial 'land-12 not started: its PR o/game#13 merged but its close found a lock busy; it stays queued'
  assert_equal "$(agent-queue show land-12 --json | jq -r '[.state, (.merged // "")] | join("|")')" 'queued|'
  assert_not_called 'claude'
  # NEGATIVE CONTROL: the lock free, the same start closes it done ok.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-12
  assert_failure 4
  assert_output --partial 'land-12 not started: its PR o/game#13 already merged; closed done'
  assert_equal "$(agent-queue show land-12 --json | jq -r .state)" done
}

# 2026-12-08 (ar-8533): shoudl-we-put-some-resilient-dif-p7 went back to the queue while its session sat idle in
# unity-core-playground agent-19, and a pass started agent-24 on it, which landed #3693: one item, two live sessions.
# A requeue drops `session:` but keeps `sessions:`, so the start reads the old conversation from there.
@test "start --item refuses an item a Claude conversation of its own still runs, and leaves it queued; once that ends it starts (ar-8533)" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "wt %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-2"'
  agent-queue add --project game --slug twice "work it once" >/dev/null
  agent-queue claim twice --sid conv-old >/dev/null
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-old"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item twice
  assert_failure 6
  assert_output --partial 'start: twice is still live in Claude conversation conv-old; it stays queued'
  assert_not_called 'wt new'
  [ -n "$(qitem queued twice)" ] || fail "the refused item left the queue"
  # NEGATIVE CONTROL: once that conversation ends, the same start goes ahead.
  rm "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item twice
  assert_success
  assert_called 'wt new'
  [ -n "$(qitem running twice)" ] || fail "the start did not move the item to running"
}

# Origin hand makes an interactive session the human's own (agent-core caller.rs), so only the human's start records it.
@test "start --item records origin hand for the human and run for an agent or a caller it cannot read; a caller that names one keeps it" {
  two_items
  local n=0 want fake named slug
  while IFS='|' read -r want named fake; do
    n=$((n + 1)) slug=who-$n
    agent-queue add --project game --slug "$slug" "$slug" >/dev/null
    START_ORIGIN=$named AGENT_CALLER_FAKE=$fake run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item "$slug"
    assert_success
    assert_equal "$slug $(qfield "$(qitem running "$slug")" origin)" "$slug $want"
  done <<'CALLERS'
hand||{"kind":"human"}
run||{"kind":"session","item":"x","claude":true}
run||{"kind":"unknown"}
hand|hand|{"kind":"machine"}
ask|ask|{"kind":"machine"}
CALLERS
}

# 2026-12-22 (ar-11526): ucp-4835 failed validation and went back to the queue while its session dea4a317 still landed
# the PR on the workstation; razer-laptop held the lease, read only its own Claude, and started 686e076f on it.
# The requeue keeps the host its run was on as ran_on:, and the start asks that host.
@test "start --item refuses a requeued item whose Claude still runs on the host it last ran on; once that ends it starts (ar-11526)" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  export WORKER_HOME="$SANDBOX/worker-home"
  stub wt 'printf "wt %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-2"'
  started_item far lab:game-agent-1 run
  sed -i 's/^session: .*/&\nsessions: conv-far\nhost: razer-laptop/' "$(qitem running far)"
  agent-queue move far queued >/dev/null
  assert_equal "$(agent-queue show far --json | jq -r '[.state, .host // "", .ran_on // "", .by // "", .last_by // ""] | join("|")')" "queued||razer-laptop||dispatch"
  # the ssh stub runs the worker's command here with WORKER_HOME as its home: this registry is the worker's live Claude
  mkdir -p "$WORKER_HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-far"}' "$$" > "$WORKER_HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item far
  assert_failure 6
  assert_output --partial 'start: far is still live in a Claude conversation on razer-laptop, where it last ran; it stays queued'
  assert_not_called 'wt new'
  grep -q 'host-claude-live' "$NOTES_FIXTURE/calls.log" || fail "razer-laptop was not asked for its Claude"
  [ -n "$(qitem queued far)" ] || fail "the refused item left the queue"
  # NEGATIVE CONTROL: once that conversation ends there, the same start goes ahead.
  rm "$WORKER_HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item far
  assert_success
  assert_called 'wt new'
  [ -n "$(qitem running far)" ] || fail "the start did not move the item to running"
}

# ar-11526: 686e076f's brief said ucp-4835's PR was green at 6e66a0d7, its land try's stamp, while dea4a317 had pushed f2eda43f.
@test "a restart of a requeued land item names the PR's head as its forge reads it now, not the head its land try stamped (ar-11526)" {
  local old=6e66a0d7aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa new=f2eda43fbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
  pr_item OPEN
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-2"'
  printf 'OPEN - %s PASS MERGEABLE - -\n' "$new" > "$NOTES_FIXTURE/pr.state"
  agent-queue add --project game --slug land-v --pr o/game#14 "land the fix" >/dev/null
  agent-queue set land-v pr_owner=land "land_tries=1 $old" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-v
  assert_success
  assert_called "Its PR o/game#14 is open and green at ${old:0:12}"
  assert_called "Its head has moved since that try was stamped at ${old:0:12}: it is at ${new:0:12} now"
  # NEGATIVE CONTROL: a PR still at the stamped head gets no such line.
  printf 'OPEN - %s PASS MERGEABLE - -\n' "$old" > "$NOTES_FIXTURE/pr.state"
  : > "$NOTES_FIXTURE/calls.log"
  agent-queue add --project game --slug land-w --pr o/game#15 "land the fix again" >/dev/null
  agent-queue set land-w pr_owner=land "land_tries=1 $old" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item land-w
  assert_success
  assert_called "Its PR o/game#15 is open and green at ${old:0:12}"
  assert_not_called 'Its head has moved'
}

@test "start --resume of one conversation refuses while another conversation of the same item still runs (ar-8533)" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  CLAUDE_CODE_SESSION_ID=conv-a agent-queue add --project game --running --slug both "both" >/dev/null
  agent-queue claim both --sid conv-b >/dev/null
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-a"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-b --item both
  assert_failure
  assert_output --partial 'start: both is still live in Claude conversation conv-a; end it before resuming conv-b'
  assert_not_called 'claude --'
  # NEGATIVE CONTROL: with conv-a ended, the resume goes ahead.
  rm "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-b --item both
  assert_success
  assert_called 'AGENT_QUEUE_ITEM=both '
}

# ar-12195: origin hand makes an interactive session the human's (agent-core caller.rs), so a resume of a fleet item must
# not record it, and a resume of the human's own item must keep it.
@test "start --resume records origin resume on a dispatched item and keeps hand on the human's" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  local want
  for want in run:resume hand:hand; do
    agent-queue add --project game --running --slug "rs-${want%%:*}" "rs" >/dev/null
    agent-queue set "rs-${want%%:*}" "origin=${want%%:*}" >/dev/null
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session "s-${want%%:*}" \
      --cwd "$SANDBOX/repos/game" --resume "conv-${want%%:*}" --item "rs-${want%%:*}"
    assert_success
    assert_equal "${want%%:*} $(qfield "$(qitem running "rs-${want%%:*}")" origin)" "${want%%:*} ${want##*:}"
  done
}
