#!/usr/bin/env bats
# fleet-dispatch, a start's launch env and sandbox, the briefs, route and fill-codex, hosts, focus and the pass order.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 131 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'main'


@test "a queue start drops CLAUDE_AUTO_DROP_TOOLS from the launch env, unless the task names one, ultracode or /loop, or it is empty" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug plain "fix the menu"
  agent-queue add --project game --slug uc "ultracode the importer"
  agent-queue add --project game --slug lp "/loop 5m check the deploy"
  agent-queue add --project game --slug wf "run a Workflow over the PRs"
  for s in plain uc lp wf; do cmd_start --item "$s" >/dev/null || fail "start $s"; done
  agent-queue add --project game --slug off "fix the footer" && CLAUDE_AUTO_DROP_TOOLS='' cmd_start --item off >/dev/null || fail "start off"
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  # The default is claude-telemetry.sh's, the one list every automated start reads.
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=plain ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode"
  [ "$(grep -c -- --disallowedTools "$NOTES_FIXTURE/cmds.log")" -eq 1 ] || fail "only plain drops tools: $(cat "$NOTES_FIXTURE/cmds.log")"
  assert_line --index 4 --partial "AGENT_QUEUE_ITEM=off ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --session-id SID --permission-mode"
  # A value that is not a list of tool names never reaches the command line.
  agent-queue add --project game --slug bad "fix the header" >/dev/null
  CLAUDE_AUTO_DROP_TOOLS='Bash(rm:*);x' run cmd_start --item bad
  assert_output --partial 'CLAUDE_AUTO_DROP_TOOLS is not a comma list of tool names'
  [ "$(grep -c -- --disallowedTools "$NOTES_FIXTURE/cmds.log")" -eq 1 ] || fail "a bad list reached the command line"
  # With the file that holds the list gone, a start says so and drops none.
  rm "$HOME/.config/shared-hooks/claude-telemetry.sh"
  agent-queue add --project game --slug gone "fix the sidebar" >/dev/null
  run cmd_start --item gone
  assert_output --partial 'claude-telemetry.sh is missing, so this start drops no tools'
  [ "$(grep -c -- --disallowedTools "$NOTES_FIXTURE/cmds.log")" -eq 1 ] || fail "a start with no list file dropped tools"
}


@test "a task keeps the dropped tools only when it names one exactly: a CI task's workflow or artifacts drops them (ar-857)" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug ci "fix the tests.yml workflow and its workflow_dispatch input"
  agent-queue add --project game --slug art "purge gh-artifacts-nas, then Artifacts older than a week"
  agent-queue add --project game --slug wfs "list the Workflows that failed"
  agent-queue add --project game --slug wf "run a Workflow over the PRs"
  for s in ci art wfs wf; do cmd_start --item "$s" >/dev/null || fail "start $s"; done
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=ci ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  assert_line --index 1 --partial "AGENT_QUEUE_ITEM=art ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  assert_line --index 2 --partial "AGENT_QUEUE_ITEM=wfs ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  # Negative control: the tool named as a word keeps every tool.
  assert_line --index 3 --partial "AGENT_QUEUE_ITEM=wf ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --session-id SID"
}


@test "with no DISPATCH_SANDBOX_PROFILE a start has no --settings and keeps the ambient GitHub token (control)" {
  sandbox_ready
  agent-queue add --project game --slug open "fix the menu"
  cmd_start --item open >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial '--settings'
  refute_output --partial 'GH_TOKEN'
}


@test "a sandboxed start passes the profile with every hard gate forced on, the git common dir writable, and no GitHub token" {
  sandbox_ready
  DISPATCH_SANDBOX_PROFILE=lane
  agent-queue add --project game --slug closed "fix the menu"
  cmd_start --item closed >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'AGENT_QUEUE_ITEM=closed '
  assert_output --partial "env -u GH_TOKEN -u GITHUB_TOKEN $(printf %q "$REPO_ROOT/.local/src/agent-run/sandbox-hold") claude --model opus"
  common="$(cd "$SANDBOX/repos/game/.git" && pwd -P)"
  run jq -c '[.sandbox.enabled, .sandbox.failIfUnavailable, .sandbox.allowUnsandboxedCommands, .sandbox.network.strictAllowlist, .sandbox.filesystem.allowWrite]' <<<"$(launch_settings)"
  assert_output "[true,true,false,true,[\"~/.agent\",\"$common\"]]"
  run jq -r '.permissions.deny[]' <<<"$(launch_settings)"
  assert_line 'Bash(rm -rf /)'
  assert_line 'Read(~/.ssh/**)'
  assert_line 'Edit(//etc/fake-cred)'
  [ -n "$(qitem running closed)" ] || fail "the item did not start"
}


@test "DISPATCH_SANDBOX_GH_TOKEN_FILE gives the pane the token by file: its value is never on the launch line" {
  sandbox_ready
  printf 'scoped-token\n' > "$SANDBOX/lane.token"
  DISPATCH_SANDBOX_PROFILE=lane DISPATCH_SANDBOX_GH_TOKEN_FILE="$SANDBOX/lane.token"
  agent-queue add --project game --slug tok "fix the menu"
  cmd_start --item tok >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial "GH_TOKEN=\"\$(tr -d '[:space:]' < ${SANDBOX// /\\ }/lane.token)\" env -u GITHUB_TOKEN $(printf %q "$REPO_ROOT/.local/src/agent-run/sandbox-hold") claude --model opus"
  refute_output --partial 'scoped-token'
  # The pane's shell can read it that way.
  run sh -c "$(grep -om1 'GH_TOKEN=.* env -u GITHUB_TOKEN' "$NOTES_FIXTURE/cmds.log") printenv GH_TOKEN"
  assert_output scoped-token
  # An unreadable token file refuses the start.
  DISPATCH_SANDBOX_GH_TOKEN_FILE="$SANDBOX/missing"
  agent-queue add --project game --slug tok2 "fix the footer"
  run cmd_start --item tok2
  assert_failure
  assert_output --partial 'is not a readable, non-empty file'
}


@test "a missing or malformed profile refuses the start: wt never runs and the item stays queued (negative control)" {
  sandbox_ready
  agent-queue add --project game --slug nope "fix the menu"
  DISPATCH_SANDBOX_PROFILE=absent
  run cmd_start --item nope
  assert_failure
  assert_output --partial 'Refusing to run unsandboxed'
  assert_output --partial 'nothing started'
  printf '{"sandbox": {"filesystem": {"allowWrite": "~/.agent"}}}\n' > "$AGENTCTL_SANDBOX_DIR/bad.json"
  DISPATCH_SANDBOX_PROFILE=bad
  run cmd_start --item nope
  assert_failure
  assert_output --partial 'not a valid profile'
  [ ! -e "$NOTES_FIXTURE/cmds.log" ] || fail "a session started without the sandbox it asked for"
  [ -n "$(qitem queued nope)" ] || fail "the item left the queue"
}


@test "a sandboxed start where sandbox-hold's lock tool is missing is refused: wt never runs and the item stays queued (ar-8869)" {
  sandbox_ready
  agent-queue add --project game --slug nolock "fix the menu"
  DISPATCH_SANDBOX_PROFILE=lane SANDBOX_HOLD_NEEDS=no-such-flock
  run cmd_start --item nolock
  assert_failure
  assert_output --partial 'needs no-such-flock on PATH (sandbox-hold); nothing started'
  [ ! -e "$NOTES_FIXTURE/cmds.log" ] || fail "a session started that sandbox-hold would refuse"
  [ -n "$(qitem queued nolock)" ] || fail "the item left the queue"
}


@test "a start on a harness that cannot enforce the profile is refused, not run open" {
  harness_ready
  sandbox_ready
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  DISPATCH_SANDBOX_PROFILE=lane
  agent-queue add --project game --slug cx "fix the menu"
  run cmd_start --item cx --harness codex --model sol
  assert_failure 2
  assert_output --partial "cannot enforce lane sandbox 'lane'"
  assert_not_called 'wt new'
}


@test "item_brief: a verify item starts on its own task and closes on proof, never a PR, whatever its title parses as" {
  project game beta "$SANDBOX/repos/game"
  it='{"slug": "verify-gm-5-3", "mode": "oneshot", "project": "agent-runtime", "title": "check(ui): verify gm-5 ranked matches", "task": "Verify epic gm-5 on game.", "type": "check", "tags": "verify", "row": "game:gm-9", "lane": "agent"}'
  run item_brief "$it"
  assert_line --index 0 'Verify epic gm-5 on game.'
  assert_output --partial 'a verify row: it ends on live proof, never a PR or agent-land'
  assert_output --partial 'agent-queue set verify-gm-5-3 note="<proof>"; notes ptask game --agent done "gm-9" --proof "<proof>"; agent-queue move verify-gm-5-3 done --status ok'
  refute_output --partial '/one-shot'
  refute_output --partial 'red-fix gate'
  refute_output --partial 'already opened'
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$it" opencode
  assert_line --index 0 'Verify epic gm-5 on game.'
  refute_output --partial 'SKILL.md'
  # negative control: without the tag the same check item is a /one-shot that lands a PR
  run item_brief "${it/\"tags\": \"verify\", /}"
  assert_line --index 0 --partial '/one-shot'
}


@test "item_brief: a measure-only item, by its measure tag or a headline opening with re-measure, closes on proof, never a PR (ar-1079)" {
  project game beta "$SANDBOX/repos/game"
  it='{"slug": "ar-793", "mode": "oneshot", "project": "agent-runtime", "title": "perf(claude): re-measure Claude Code startup after the ar-491 fix", "task": "Re-measure startup.", "type": "perf", "row": "game:ar-793", "lane": "agent"}'
  run item_brief "$it"
  assert_line --index 0 'Re-measure startup.'
  assert_output --partial 'a measure row: it ends on live proof, never a PR or agent-land'
  refute_output --partial '/one-shot'
  refute_output --partial 'red-fix gate'
  tagged='{"slug": "m", "mode": "oneshot", "project": "agent-runtime", "title": "perf(ci): the 24h numbers after #812", "task": "Read the window.", "type": "perf", "tags": "measure", "lane": "agent"}'
  run item_brief "$tagged"
  assert_line --index 0 'Read the window.'
  assert_output --partial 'a measure row: it ends on live proof'
  # Negative control: a perf fix that only names a measured number is still a /one-shot that lands a PR.
  run item_brief '{"slug": "p", "mode": "oneshot", "project": "agent-runtime", "title": "perf(ci): settle burst slots on measured load", "task": "Settle slots.", "type": "perf", "lane": "agent"}'
  assert_line --index 0 --partial '/one-shot'
}


@test "pr_line: an item with no PR names none, so its session is never told to check out PR null" {
  run pr_line '{"slug": "a", "pr": null}'
  assert_output ''
  run pr_line '{"slug": "a"}'
  assert_output ''
  run pr_line '{"slug": "a", "pr": "o/game#12"}'
  assert_output --partial 'already opened o/game#12'
}


@test "item_brief: a phase stacked on its after: item's open PR is told its gate is met and to build now (ar-5878)" {
  it='{"slug": "p6", "mode": "oneshot", "project": "game", "title": "feat(game): P6", "task": "feat(game): P6 #after/p5", "after": "p5", "stacked_on": "p5=o/game#12"}'
  run item_brief "$it"
  assert_success
  assert_output --partial "This item is stacked on p5's open PR o/game#12"
  assert_output --partial 'Build on it now and open your own PR'
  # A plan stage and a kind that opens no PR are told their base, never to build or land.
  run item_brief "$(jq -c '.mode = "plan"' <<<"$it")"
  assert_output --partial "stacked on p5's open PR o/game#12"
  refute_output --partial 'Build on it now'
  run item_brief "$(jq -c '.tags = "measure"' <<<"$it")"
  assert_output --partial "stacked on p5's open PR o/game#12"
  refute_output --partial 'Build on it now'
  # Negative control: an unstacked item gets no line.
  run item_brief "$(jq -c 'del(.stacked_on)' <<<"$it")"
  refute_output --partial 'stacked on'
}


@test "item_brief: a PR-exit item is told to retype itself check when it ends in a verdict or filed rows, and no other brief is (ar-9061)" {
  line='run agent-queue set fx type=check before closing it with agent-queue move fx done --status ok'
  mk() { jq -cn --arg t "$1" --arg g "${2:-}" '{slug: "fx", mode: "oneshot", project: "agent-runtime", title: ($t + "(x): y"), task: "Do y.", type: $t, tags: $g, lane: "agent"}'; }
  run item_brief "$(mk fix)"
  assert_output --partial "$line"
  assert_output --partial 'A real fix that ends with no PR keeps its type.'
  run item_brief "$(mk chore)"
  assert_output --partial "$line"
  # negative controls: a check, doc+ask and proof item, a red, a plan item and a canary carry none
  for t in check research release; do
    run item_brief "$(mk "$t")"
    refute_output --partial 'type=check before closing'
  done
  run item_brief "$(mk fix red)"
  refute_output --partial 'type=check before closing'
  run item_brief "$(mk fix | jq -c '.mode = "plan"')"
  refute_output --partial 'type=check before closing'
  run item_brief "$(mk fix canary | jq -c '.from = "canary"')"
  refute_output --partial 'type=check before closing'
}


@test "item_brief for claude-cloud names the Item and Task lines and leaves out local tooling" {
  run item_brief '{"slug": "cloud-fix", "mode": "oneshot", "project": "game", "title": "fix(game): x", "task": "fix(game): x"}' claude-cloud
  assert_success
  assert_output --partial 'fix(game): x'
  assert_output --partial 'The PR body carries the line "Item: cloud-fix"'
  assert_output --partial 'Never merge it'
  refute_output --partial '/one-shot'
  refute_output --partial 'agent-land <N>'
}


@test "claude-cloud-run records the session URL, finds the PR by its exact Item line, and parks the item in review on it" {
  cloud_run_ready
  ss_answer prs.out '[{"number": 7, "created_at": "2000-01-01T00:00:00Z", "items": ["cloud-fix"]}, {"number": 8, "created_at": "2099-01-01T00:00:00Z", "items": ["cloud-fix-extra"]}, {"number": 9, "created_at": "2099-01-01T00:00:00Z", "items": ["other", "cloud-fix"]}]'
  run "$REPO_ROOT/.local/bin/claude-cloud-run" cloud-fix acme/game "do the task"
  assert_success
  assert_called 'claude --cloud do the task'
  assert_called 'schedules-sync prs acme/game --state all --since '
  assert_not_called 'gh '
  f=$(qitem review cloud-fix)
  [ -n "$f" ] || fail "the item is not in review"
  assert_equal "$(qfield "$f" pr)" 'acme/game#9'
  grep -q 'https://claude.ai/code/session_01AbC' "$f" || fail "the session URL is not on the item"
}


@test "claude-cloud-run exits 1 at once when the create fails, and polls nothing" {
  cloud_run_ready
  stub claude 'echo "claude $*" >> "$NOTES_FIXTURE/calls.log"; exit 3'
  CLOUD_TIMEOUT_MIN=60 run "$REPO_ROOT/.local/bin/claude-cloud-run" cloud-fix acme/game "do the task"
  assert_failure
  assert_not_called 'schedules-sync prs acme/game --state all'
  grep -q 'create failed (exit 3)' "$(qitem running cloud-fix)" || fail "the item is not flagged"
}


@test "claude-cloud-run names a PR store failure instead of reading it as no PR yet, and never takes an older PR" {
  cloud_run_ready
  ss_answer prs.rc 1
  ss_answer prs.err 'the store is stale'
  CLOUD_TIMEOUT_MIN=0 run "$REPO_ROOT/.local/bin/claude-cloud-run" cloud-fix acme/game "do the task"
  assert_failure
  assert_output --partial 'the PR store cannot answer for acme/game: the store is stale'
  rm -f "$SS_FIXTURE/ss.prs.rc" "$SS_FIXTURE/ss.prs.err"
  ss_answer prs.out '[{"number": 7, "created_at": "2000-01-01T00:00:00Z", "items": ["cloud-fix"]}]'
  CLOUD_TIMEOUT_MIN=0 run "$REPO_ROOT/.local/bin/claude-cloud-run" cloud-fix acme/game "do the task"
  assert_failure
  [ -n "$(qitem running cloud-fix)" ] || fail "an older PR moved the item"
}


@test "claude-cloud-run past its timeout with no PR exits 1 and flags the item, which stays running" {
  cloud_run_ready
  ss_answer prs.out '[{"number": 8, "created_at": "2099-01-01T00:00:00Z", "items": ["other"]}]'
  CLOUD_TIMEOUT_MIN=0 run "$REPO_ROOT/.local/bin/claude-cloud-run" cloud-fix acme/game "do the task"
  assert_failure
  f=$(qitem running cloud-fix)
  [ -n "$f" ] || fail "the item left running"
  grep -q 'opened no PR in 0 min' "$f" || fail "the item is not flagged"
}


@test "route keeps an excluded kind of work off a headless harness, pinned or not, and fails closed on an unreadable list" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES MATRIX=$HOME/.config/fleet-bench/matrix.json   # the sourced script read both before route_ready set them
  local it v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"candidates":[{"harness":"claude","model":"sonnet","fit":0},{"harness":"codex","model":"sol","fit":0}]}'
  ACCT_ROWS='{"accounts":[],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  refused() { ! route "$1" "$v" || fail "routed to $ROUTE_HARNESS: $1"; assert_equal "$ROUTE_WHY" "$2"; }
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"deploy the new ingress"}' \
    "codex: runs headless, and this is deploy work (excluded in $MATRIX); claude: no account has room"
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"rotate the SOPS key"}' \
    "codex: runs headless, and this is secrets work (excluded in $MATRIX); claude: no account has room"
  # A Unity stack item the human requested needs the editor; the tag counts as #requested.
  refused '{"slug":"x","project":"arena","mode":"oneshot","title":"the ball sticks to the wall","tags":"requested"}' \
    "codex: runs headless, and this is unity-editor work (excluded in $MATRIX); claude: no account has room"
  # Pinned is no way around it.
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"fix prod dns","agent":"codex","model":"sol"}' \
    "codex: runs headless, and this is prod work (excluded in $MATRIX)"
  # An item with no title is read by its task's first line, the headline every log uses.
  refused '{"slug":"x","project":"game","mode":"oneshot","task":"\n  kubectl apply the ingress\nmore"}' \
    "codex: runs headless, and this is deploy work (excluded in $MATRIX); claude: no account has room"
  # Live host ops: the 2026-11-10 Codex item that drained and deregistered 4 runners (its task's first line), deregister, systemctl.
  refused '{"slug":"x","project":"game","mode":"oneshot","task":"fix(ci): razer-laptop runners run 3-5x slow. Find the host cause or drain it."}' \
    "codex: runs headless, and this is host-ops work (excluded in $MATRIX); claude: no account has room"
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"deregister the razer runners from the org"}' \
    "codex: runs headless, and this is host-ops work (excluded in $MATRIX); claude: no account has room"
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"sudo systemctl --user restart the runner units on asus"}' \
    "codex: runs headless, and this is host-ops work (excluded in $MATRIX); claude: no account has room"
  # Negative controls: near misses (product, not prod; a drain with no host or runner; systemctl status; unregister with no runner; the word null, which the
  # kind-less mode entries would match if they read as a "null" pattern), the same tag off the Unity stack, and plain work route to codex.
  # (codex holds unity_gate here, so the Unity item reaches the exclusion list this test is about.)
  harness_set '.harnesses.codex.capabilities = ["unity_gate"]'
  for it in '{"slug":"x","project":"game","mode":"oneshot","title":"fix the product page"}' \
    '{"slug":"x","project":"game","mode":"oneshot","title":"fix(mem0): drain lines end in a backslash"}' \
    '{"slug":"x","project":"game","mode":"oneshot","title":"show systemctl status of the runner in the panel"}' \
    '{"slug":"x","project":"game","mode":"oneshot","title":"unregister the service worker on logout"}' \
    '{"slug":"x","project":"game","mode":"oneshot","title":"a null kind prints as null in the menu"}' \
    '{"slug":"x","project":"game","mode":"oneshot","title":"open the editor pane","tags":"requested"}' \
    '{"slug":"x","project":"arena","mode":"oneshot","title":"fix the menu sides"}'; do
    route "$it" "$v" || fail "refused ($ROUTE_WHY): $it"
    assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  done
  # Claude takes excluded work as before.
  ACCT_RC=0
  route '{"slug":"x","project":"game","mode":"oneshot","title":"deploy the new ingress"}' "$v" || fail "claude refused: $ROUTE_WHY"
  assert_equal "$ROUTE_HARNESS" claude
  # An unreadable list keeps every headless harness off, never open.
  ACCT_RC=1 MATRIX="$SANDBOX/no-matrix.json"
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu sides"}' \
    "codex: runs headless, and the exclusion list $SANDBOX/no-matrix.json is unreadable or has a bad match; claude: no account has room"
  # So does a `match` that is not a valid ERE: grep's error is not a miss.
  jq '.excluded[0].match = "(deploy"' "$HOME/.config/fleet-bench/matrix.json" > "$SANDBOX/bad-match.json"
  MATRIX="$SANDBOX/bad-match.json"
  refused '{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu sides"}' \
    "codex: runs headless, and the exclusion list $SANDBOX/bad-match.json is unreadable or has a bad match; claude: no account has room"
}
