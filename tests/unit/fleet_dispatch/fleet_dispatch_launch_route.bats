#!/usr/bin/env bats
# fleet-dispatch, a start's launch env and sandbox, the briefs, route and fill-codex, hosts, focus and the pass order.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 70 (estimated from the 162 s its source file measured over 102 tests; tests/shard.sh reads it until main's table lists this file)

load 'main'

# stale_fixture -- game agent rows skipped (DISPATCH_TODAY 2026-11-26, DISPATCH_STALE_DAYS 14): sx-1 #high since
# 11-01 (judged again 11-20 on the same text), sx-2 #low since 11-01, sx-3 #low since 11-01 that sx-7 gates
# #after/ on, sx-4 skipped 11-01 on older text and 11-20 on this one, sx-5 #low edited since its skip, sx-6
# #plan, sx-7 gated on sx-3, sx-8 a parent of open sx-9, sx-9 dispatched 11-01
stale_fixture() {
  printf '%s\n' '- (needs-person) a device run' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TODAY=2026-11-26
  row game agent sx-1 "- [ ] fix(game): crash on load #high $T <!-- id:sx-1 -->"
  row game agent sx-2 "- [ ] chore(game): tidy the menu #low $T <!-- id:sx-2 -->"
  row game agent sx-3 "- [ ] chore(game): rename the scene #low $T <!-- id:sx-3 -->"
  row game agent sx-4 "- [ ] fix(game): rewritten row $T <!-- id:sx-4 -->"
  row game agent sx-5 "- [ ] chore(game): edited row #low $T <!-- id:sx-5 -->"
  row game agent sx-6 "- [ ] fix(game): waits on its plan #plan $T <!-- id:sx-6 -->"
  row game agent sx-7 "- [ ] fix(game): after the rename #after/sx-3 $T <!-- id:sx-7 -->"
  row game agent sx-8 "- [ ] feat(game): the parent $T <!-- id:sx-8 -->"
  row game agent sx-9 "- [ ] fix(game): a child #of/sx-8 $T <!-- id:sx-9 -->"
  local k
  for k in sx-1 sx-2 sx-3 sx-5 sx-6 sx-7 sx-8; do skipv "$k" unclear 'which scene is meant'; done
  skipv sx-4 needs-person 'needs a device'
  verdict game agent sx-9 dispatch
  # sx-1 judged again on the same text on 11-20; sx-4 skipped on 11-01 on an older text, then on its own on 11-20
  jq -c --arg old 2026-11-01T09:00:00-08:00 --arg new 2026-11-20T09:00:00-08:00 '
    if .key == "sx-4" then (.line = "oldtext" | .at = $old), (.at = $new)
    elif .key == "sx-1" then (.at = $old), (.at = $new) else .at = $old end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  sed -i 's/edited row/edited row, now clear/' "$NOTES_FIXTURE/rows.game.agent"
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo "ask-$(grep -c "^agent-ask post" "$NOTES_FIXTURE/calls.log")"; exit 0'
}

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
  assert_output --partial 'env -u GH_TOKEN -u GITHUB_TOKEN claude --model opus'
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
  assert_output --partial "GH_TOKEN=\"\$(tr -d '[:space:]' < ${SANDBOX// /\\ }/lane.token)\" env -u GITHUB_TOKEN claude --model opus"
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

@test "route keeps a fleet worker's item and a sandboxed one on claude" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"candidates":[{"harness":"claude","model":"sonnet","fit":0},{"harness":"codex","model":"sol","fit":0}]}'
  ACCT_ROWS='{"accounts":[],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  route "$it" "$v" || fail "nothing set: codex with room did not take it ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  PLACE_HOST=razer-laptop HOST_KIT[razer-laptop]=claude   # the worker has claude, and lists no codex
  ! route "$it" "$v" || fail "a worker's item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" 'codex: placed on razer-laptop, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts); claude: no account has room'
  # Negative control: a worker whose kit has no claude does not take the claude pick either.
  HOST_KIT[razer-laptop]=''
  ! route "$it" "$v" || fail "a kit-less worker's item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" 'codex: placed on razer-laptop, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts); claude: placed on razer-laptop, which does not run it (fleet-dispatch hosts)'
  PLACE_HOST='' DISPATCH_SANDBOX_PROFILE=lane
  ! route "$it" "$v" || fail "a sandboxed item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" "codex: it lacks the lane_sandbox capability (capabilities in $HARNESSES): no launcher applies a lane profile; claude: no account has room"
}

# A capability the map declares gates what route() hands a harness: a stack-bound one (unity_gate) gates the
# PR-opening kinds of that stack's projects, so a harness lacking it is refused and one listing it is not;
# adding a harness or a capability is a map entry, never code.
@test "route refuses a PR item of a capability's stack to a harness that lacks it, and takes it once the map lists it" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"arena","mode":"oneshot","title":"fix the arena menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"candidates":[{"harness":"codex","model":"sol","fit":0},{"harness":"lazer-reserve","model":"sonnet","fit":1}]}'
  ACCT_ROWS='{"accounts":[],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}},{"name":"reserve","rank":2,"room":{"ok":true,"why":"it has room"}}]}'
  route "$it" "$v" || fail "lazer-reserve lists unity_gate and was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" lazer-reserve
  # codex lists none: it is refused with the map's why, and lazer-reserve takes it.
  assert_equal "$(harness_needs_why codex "$it" 1 0 || true)" "it lacks the unity_gate capability (capabilities in $HARNESSES): a unity PR needs the CI gate line"
  # A harness map entry is all it takes: listing it there lets codex take the item.
  harness_set '.harnesses.codex.capabilities = ["unity_gate"]'
  route "$it" "$v" || fail "codex lists unity_gate and was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" codex
  # A project outside the stack needs nothing.
  harness_set '.harnesses.codex.capabilities = []'
  harness_needs_why codex '{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' 1 0
  # A verify row only reports (kinds.json does not register it), so it needs no gate either.
  harness_needs_why codex '{"slug":"x","project":"arena","type":"verify","mode":"oneshot","title":"verify the arena menu"}' 1 0
  # A canary replays a merged PR and opens none, so it needs no gate.
  harness_needs_why codex '{"slug":"x","project":"arena","mode":"oneshot","title":"canary","from":"canary","tags":"canary","canary":"c1"}' 1 0
}

@test "an unreadable stack list fails the capability check closed" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  local it='{"slug":"x","project":"arena","mode":"oneshot","title":"fix the arena menu"}' rc=0 out
  printf 'not json\n' > "$HOME/.config/fleet-bench/matrix.json"
  out=$(harness_needs_why codex "$it" 1 0) || rc=$?
  assert_equal "$rc" 2
  assert_equal "$out" "the stack list $MATRIX is unreadable, so what arena needs is unknown"
}

@test "fill-codex: a codex trial pick runs on codex:sol while Claude has room or none, and falls to claude only when the Codex source is full" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=0 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"lane":"sonnet","by":"llm","trial":"codex:sol","candidates":[{"harness":"codex","model":"sol","fit":0},{"harness":"claude","model":"sonnet","fit":1}]}'
  # Codex behind its week's pace (model-lane's fill target made it the trial pick) and a Claude account with room: codex still takes it.
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  route "$it" "$v" || fail "the codex trial pick was refused with Claude open ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  # Every Claude account full: the same.
  ACCT_RC=1
  route "$it" "$v" || fail "the codex trial pick was refused with Claude full ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  # Negative control: the Codex source out of room (its reserve, max_live or pace) sends the item to claude, never past the source's own cap.
  ACCT_RC=0
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"codex","rank":1,"room":{"ok":false,"reasons":["reserve"],"why":"inside its reserve"}}]}'
  route "$it" "$v" || fail "claude with room did not take it when codex was full ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" claude
}

@test "fill-codex: the dispatch codex source keeps at most 20 percent of its week back, so a week can end at 80 percent used" {
  run grep -E '^codex +codex ' "$REPO_ROOT/.config/claude-acct/sources"
  assert_success
  [[ $output =~ (^| )reserve=([0-9]+) ]] || fail "the codex row names no reserve: $output"
  [ "${BASH_REMATCH[2]}" -le 20 ] || fail "the codex dispatch reserve is ${BASH_REMATCH[2]} percent: dispatch stops at $((100 - BASH_REMATCH[2])) percent used, short of the 80 percent a filled week reaches"
}

@test "a metered harness is overflow: only a promoted class or its trial pick, only with no account room, only tier 1" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"paid","rank":0.5,"room":{"ok":true,"why":"it has room"}}]}'
  # A plain fallback fit: paid has room and ranks first, but no score put it there.
  v='{"candidates":[{"harness":"claude","model":"opus","fit":0},{"harness":"paid","model":"glm","fit":1}]}'
  ! route "$it" "$v" || fail "an unscored paid fallback took the item"
  assert_equal "$ROUTE_WHY" 'claude: no account has room; paid: pay-per-use, so it takes only a class it was promoted for or its trial pick'
  # Promoted for the class, with no account room: the overflow takes it.
  v='{"promoted":["paid:glm"],"candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":0}]}'
  route "$it" "$v" || fail "a promoted paid with room did not take the item ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'paid glm'
  # The trial pick counts the same.
  v='{"trial":"paid:glm","candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":1}]}'
  route "$it" "$v" || fail "the paid trial pick did not take the item ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" paid
  # Negative control: an account with room takes it, though paid ranks first at the same fit.
  ACCT_RC=0
  v='{"promoted":["paid:glm"],"candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":0}]}'
  route "$it" "$v" || fail "nothing set: claude with room did not take it ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" claude
  # Past tier 1 it waits rather than spend.
  ACCT_RC=1 it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu","tags":"tier2"}'
  ! route "$it" "$v" || fail "a tier-2 item went to paid"
  assert_equal "$ROUTE_WHY" 'paid: pay-per-use takes tier-1 work only, and this is tier 2; claude: no account has room'
  # A pinned item (a canary) is the human's pairing: none of this applies.
  it='{"slug":"x","project":"game","mode":"oneshot","title":"canary","agent":"paid","model":"glm","tags":"tier2"}'
  route "$it" '' || fail "a pinned paid item was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" paid
}

@test "routing never lifts another gate: load holds it" {
  route_ready
  srcs codex:ok:5
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  refuses 'over the'
  assert_not_called 'agent-codex'
}

@test "the gate opens on another source's room, and with none says so" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  refuses 'no account has room; alt is the closest, 4 points over its weekly pace, and no other source has room'
  srcs codex:ok:5
  run gate
  refute_output --partial 'no account has room'
  # A source no harness spends opens nothing.
  srcs lazer:ok:5
  run gate
  assert_output --partial 'and no other source has room'
}

@test "hosts lists the roster with what a pass reads from each worker" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r '"\(.name) \(.dest) \(.free) \(.why)"' <<<"$output")" 'razer-laptop kb@192.0.2.26 1 '
  assert_called 'ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 22 kb@192.0.2.26'
}

@test "hosts names the queued items no worker could take, heavy and plan ones too, and why" {
  # 2026-11-19: Razer sat idle while the board's work was in repos it had not cloned. A heavy
  # item and a plan item are placeable since ar-2891, so a repo no worker clones is their gap too.
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/site"
  project game beta "$SANDBOX/repos/game"
  project site beta "$SANDBOX/repos/site"
  worker '2.0 16 1 50'
  queued_item in-game low "$(date -u +%FT%TZ)"
  for s in site-a site-b site-heavy site-plan; do
    queued_item "$s" low "$(date -u +%FT%TZ)"
    sed -i 's/^project: game$/project: site/' "$(qitem queued "$s")"
  done
  sed -i 's/^mode: oneshot$/&\nweight: heavy/' "$(qitem queued site-heavy)"
  sed -i 's/^mode: oneshot$/&\nplan: p.md/' "$(qitem queued site-plan)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_output --partial "unplaceable: site, 4 queued items: no worker clones $SANDBOX/repos/site"
  # Negative control: the item in a repo the worker clones is placeable, so no line names game.
  refute_output --partial 'unplaceable: game'
  # A harness no worker runs is the other reason; --json stays one row per worker.
  sed -i 's/^agent: claude$/agent: codex/' "$(qitem queued in-game)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'unplaceable: game, 1 queued item: no worker runs codex ready'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  refute_output --partial unplaceable
  # A codex item that resumes its thread here (its rollout is in this machine's ~/.codex) stays
  # here by design, so it is no gap (host_agent).
  jq -n '{harnesses: {codex: {source: "codex", end_classifier: "codex", headless: true, resume: true, timeout_min: 120, models: {sol: "gpt-6.1-sol"}}}}' > "$SANDBOX/harnesses.json"
  export DISPATCH_HARNESSES="$SANDBOX/harnesses.json"
  codex_ran in-game th-1
  [ -f "$(qitem queued in-game)" ]
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial 'unplaceable: game'
  assert_output --partial 'unplaceable: site'
}

@test "a worker whose probe finds no checkout of a repo it lists takes no item of it, and hosts says so" {
  # 2026-11-24 (ar-5245): razer-laptop listed unity-core-playground but never cloned it, so every pass placed
  # an item there and its wt died with "not a directory", leaving the item queued for the next pass.
  mkdir -p "$SANDBOX/repos/game"
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  queued_item in-game low "$(date -u +%FT%TZ)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial unplaceable
  refute_output --partial 'no checkout'
  echo "$SANDBOX/repos/game" > "$NOTES_FIXTURE/ssh.missing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_output --partial "unplaceable: game, 1 queued item: razer-laptop lists $SANDBOX/repos/game but has no checkout there"
  assert_output --partial "; no checkout of $SANDBOX/repos/game"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r '.missing[0]' <<<"$output")" "$SANDBOX/repos/game"
}

@test "hosts counts a worker's Claude items past the reap grace with no transcript as stuck at start" {
  # 2026-11-18: 27 sessions sat on razer-laptop's first-run screen for hours and nothing paged.
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item working; sed -i 's/^session: .*/&\nsessions: aaa-1 aaa-2\naccount: bnb/' "$(qitem running working)"
  remote_item picker;  sed -i 's/^session: .*/&\nsessions: bbb-1\naccount: main/' "$(qitem running picker)"
  remote_item booting; sed -i "s/^started: .*/started: $(date -u +%FT%TZ)/; s/^session: .*/&\nsessions: ccc-1/" "$(qitem running booting)"
  remote_item plain;   sed -i 's/^session: .*/&\nsessions: ddd-1/' "$(qitem running plain)"
  # The worker's home: the stub ssh runs each command here. claude-acct link makes an account's
  # projects a link to main's, so find must follow it. The item with no account has had its turn.
  mkdir -p "$HOME/.claude/projects/-w" "$HOME/.claude-bnb"
  ln -s "$HOME/.claude/projects" "$HOME/.claude-bnb/projects"
  : > "$HOME/.claude/projects/-w/aaa-2.jsonl"
  : > "$HOME/.claude/projects/-w/ddd-1.jsonl"
  cd "$HOME"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r .stuck <<<"$output")" 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial '1 stuck at start'
  # Once it writes its transcript it is not stuck; a worker that does not answer is unknown, not 0.
  : > "$HOME/.claude/projects/-w/bbb-1.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .stuck <<<"$output")" 0
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .stuck <<<"$output")" null
}

@test "a worker gone from the roster cannot answer for its item, so reap settles it by its PR" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  sed -i 's/^\( *\)razer-laptop:$/\1other-laptop:/' "$FLEET_INVENTORY"; unset FLEET_HOSTS_JSON
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "held an item whose host left the roster"
}

@test "focus: candidates keep every project's rows, and suggest names no focus hold" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game agent 'game row' "- [ ] game row $T"
  row app agent 'app row' "- [ ] app row $T"
  row app agent 'app asked' "- [ ] app asked #requested $T"
  # Negative control: with no focus, every row is a candidate too.
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'app asked,app row,game row'
  focus_on game
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'app asked,app row,game row'
  SUGGEST=1 run cmd_candidates
  assert_equal "$(jq -r 'select(.key == "app row") | .off // ""' <<<"$output")" ''
}

@test "focus: a focus project ranks nothing: the more urgent row elsewhere goes first, and why names no project" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  focus_on game
  row app agent 'app asked' "- [ ] app asked #requested #urgent $T"
  row game agent 'game row' "- [ ] game row #low $T"
  ranked app agent 'app asked' "$(fk 3 0 0)"
  ranked game agent 'game row' "$(fk 3 2 1)"
  run cmd_candidates
  assert_success
  run jq -sr "$RANK_JQ"'rank[] | "\(.key): \(.why)"' <<<"$output"
  assert_line --index 0 --partial 'app asked: '
  assert_line --index 1 --partial 'game row: '
  refute_output --partial 'project'
}

@test "focus: promote tags a #requested row's item requested, which puts it in the requested class" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row app human 'asked one' '- [ ] asked one #requested <!-- id:gm-7 -->'
  row app human 'plain one' '- [ ] plain one <!-- id:gm-8 -->'
  row app human 'asked two' '- [ ] asked two #requested <!-- id:gm-9 -->'
  focus_on game
  for k in 7 8; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", lane: "human", key: $k}')" "" task
    assert_success
  done
  run promote "$(jq -cn '{profile: "bnb", project: "app", lane: "human", key: "gm-9"}')" requested task
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" requested
  assert_equal "$(qfield "$(qitem queued gm-8)" tags)" ''
  assert_equal "$(qfield "$(qitem queued gm-9)" tags)" requested
  run agent-queue list --json --state queued
  assert_equal "$(jq -r 'select(.slug == "gm-8") | .hold // "none"' <<<"$output")" none
}

@test "promote: a #needs/cluster row's item carries needs:cluster, a tag in its proof stamp does not" {
  project app beta "$SANDBOX/repos/app"
  row app agent 'login one' '- [ ] login one #needs/cluster <!-- id:gm-7 -->'
  row app agent 'plain one' '- [ ] plain one <!-- id:gm-8 note:#needs/cluster -->'
  for k in 7 8; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", lane: "agent", key: $k}')" "" task
    assert_success
  done
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" needs:cluster
  assert_equal "$(qfield "$(qitem queued gm-8)" tags)" ''
  row app agent 'tagged one' '- [ ] tagged one #needs/cluster <!-- id:gm-9 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "app", lane: "agent", key: "gm-9"}')" needs:cluster task
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-9)" tags)" needs:cluster
}

@test "focus: a focus with no work does not trip starved" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project app --slug a1 --priority low "app work" >/dev/null
  focus_on game
  run cmd_starved
  assert_success
  refute_output --partial 'focus:'
}

@test "focus: headroom names the focus and counts the runnable items it has; stats publishes the project count" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -c '[.focus, .focus_runnable, .runnable]' <<<"$output")" '[[],0,2]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  refute_output --partial 'focus:'
  focus_on game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -c '[.focus, .focus_runnable, .runnable]' <<<"$output")" '[["game"],1,2]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'focus:     game, whose release windows run as sprints; 1 runnable item(s) of it'
  run dispatch_stats
  assert_equal "$(jq -c '[.focus_projects, has("held_focus")]' <<<"$output")" '[1,false]'
}

@test "pass order: the reds the red floor has slots for, then the short items, then reds past the floor and cleanup" {
  local items
  items=$(printf '%s\n' '{"slug":"r1","tags":"red"}' '{"slug":"w1","tags":"red watch"}' '{"slug":"r2","tags":"red"}' \
    '{"slug":"c1","tags":"cleanup tier3"}' '{"slug":"u1","tags":"","short":true}' '{"slug":"u2","short":true}')
  red_floor_slots() { echo 2; }
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'w1 r1 u1 u2 r2 c1 '
  # No red floor slot (DISPATCH_RED_FLOOR=0, or the floor full): the short items lead every red.
  red_floor_slots() { echo 0; }
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'u1 u2 r1 w1 r2 c1 '
  # Negative control: with no short item and no slot the order is agent-queue's.
  assert_equal "$(pass_order "$(jq -c 'del(.short)' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'r1 w1 r2 c1 u1 u2 '
  assert_equal "$(pass_order '')" ''
}

@test "pass order: the human's urgent item keeps its place ahead of the short items; an urgent red past the floor does not" {
  local items
  items=$(printf '%s\n' '{"slug":"r1","tags":"red","priority":"urgent"}' '{"slug":"r2","tags":"red","priority":"urgent"}' \
    '{"slug":"h1","priority":"urgent"}' '{"slug":"u1","short":true}' '{"slug":"c1","tags":"cleanup"}')
  red_floor_slots() { echo 1; }
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'r1 h1 u1 r2 c1 '
  # Negative control: h1 at high is no runs_now item, so the short item goes ahead of it.
  assert_equal "$(pass_order "$(jq -c 'if .slug == "h1" then .priority = "high" else . end' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'r1 u1 r2 h1 c1 '
  # Input jq cannot read is named and passed on in queue order, never dropped.
  run pass_order 'not json'
  assert_output --partial 'pass_order: jq could not read'
  assert_output --partial 'not json'
}

@test "pass order: a run pass fills a short class's gap ahead of a red past the red floor and a cleanup row" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_RED_FLOOR=1 DISPATCH_PER_PASS=2
  agent-queue add --project app --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project app --slug r2 --tags 'red cause:b' "fix r2" >/dev/null
  agent-queue add --project app --slug c1 --priority high --tags 'cleanup tier3' "chore: c1" >/dev/null
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  # Negative control first: no minimum, so the pass's two starts go in agent-queue's order, reds first.
  short_game_classes 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z0-9]*' <<<"$output" | tr '\n' ' ')" 'would start queue item r1 would start queue item r2 '
  short_game_classes 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r1'
  assert_output --partial 'started queue item g1'
  refute_output --partial 'started queue item r2'
  refute_output --partial 'started queue item c1'
}

@test "pass order: a short class's item starts past the weekly pace alone; a plain item waits" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  acct alt:pace:/home/u/.claude-personal
  export DISPATCH_RUN_FLOOR=0 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project app --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  # Negative control first: the class at its minimum, so the weekly pace holds every item.
  short_game_classes 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  short_game_classes 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'the items of a class under its classes.json min_live start past the weekly pace'
  assert_output --partial 'started queue item g1 on the class floor, past the weekly pace'
  refute_output --partial 'started queue item p'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
}

@test "pass order: the class floor lifts the pace reason alone: the reserve, the 5h window, committed burn and load still hold" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_RUN_FLOOR=0 DISPATCH_RED_FLOOR=0
  short_game_classes 1
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  for r in pace,five_hour pace,committed reserve,pace; do
    acct "alt:$r:/home/u/.claude-personal"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_output --partial 'no account has room; alt is the closest'
    assert_not_called 'wt new'
  done
  acct alt:pace:/home/u/.claude-personal
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'is over the'
  assert_not_called 'wt new'
}

@test "ask_stale_skips: a skip held 14 days asks about a #high row or a #low one another row gates on, and keeps a #low one in improvements.md and drops it" {
  # NEGATIVE CONTROL: before ar-2933 nothing revisited a skip, so all three sat on the board for good.
  stale_fixture
  run ask_stale_skips --dry-run
  assert_success
  assert_output "$(printf 'ask\tgame\tsx-1\tunclear\t25\ndrop\tgame\tsx-2\tunclear\t25\nask\tgame\tsx-3\tunclear\t25\nstale: ask 2 drop 1')"
  run ask_stale_skips
  assert_success
  assert_line 'asked about game: sx-1 (skipped 25 days, unclear, ask ask-1)'
  assert_line 'dropped game: sx-2 to improvements.md (skipped 25 days, unclear)'
  assert_line 'asked about game: sx-3 (skipped 25 days, unclear, ask ask-2)'
  local post; post=$(grep '^agent-ask post' "$NOTES_FIXTURE/calls.log" | head -1)
  [[ $post == *'--kind gate --project game'* ]] || fail "not a gate for game: $post"
  [[ $post == *"start=start the row as it reads now, past the judge's skip|drop=drop the row from the board"* ]] || fail "options: $post"
  [[ $post == *'skipped it since 2026-11-01 (unclear: which scene is meant)'* ]] || fail "context: $post"
  [[ $post == *'Keep board row sx-1, which dispatch has skipped for 25 days?'* ]] || fail "question: $post"
  grep -q '#ask/ask-1/start <!-- id:sx-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "sx-1 not gated on its ask"
  grep -q 'improve game --why dispatch skipped it (unclear: which scene is meant) for 25 days.* -- chore(game): tidy the menu #low' "$NOTES_FIXTURE/calls.log" || fail "sx-2 not kept in improvements.md"
  grep -q 'ptask game --agent drop sx-2 --why kept in game improvements.md: dispatch skipped it' "$NOTES_FIXTURE/calls.log" || fail "sx-2 not dropped with its why"
  # each asked row is gated now, so a second pass asks nothing again
  run ask_stale_skips --dry-run
  assert_output 'stale: '
}

@test "ask_stale_skips: a row fleet-triage triage filed by key is never asked about or dropped, however old its skip (ar-6265)" {
  stale_fixture
  row game agent sx-10 "- [ ] check(watch): board-chain tripped since 2026-11-05, expected: x #high $T <!-- id:sx-10 -->"
  row game agent sx-11 "- [ ] fix(hold): briefing went red #low $T <!-- id:sx-11 -->"
  skipv sx-10 needs-person 'Watch pages the human'; skipv sx-11 unclear 'which hold'
  jq -c 'if (.key | IN("sx-10", "sx-11")) then .at = "2026-11-01T09:00:00-08:00" else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run ask_stale_skips --dry-run
  assert_success
  refute_output --partial 'sx-10'
  refute_output --partial 'sx-11'
  # NEGATIVE CONTROL: the fixture's plain stale rows are still asked about or dropped
  assert_output --partial "$(printf 'ask\tgame\tsx-1\tunclear\t25')"
  assert_output --partial "$(printf 'drop\tgame\tsx-2\tunclear\t25')"
}

@test "ask_stale_skips: DISPATCH_STALE_MAX caps a day, DISPATCH_STALE_DAYS 0 is off, and a failed gate cancels the ask" {
  stale_fixture
  DISPATCH_STALE_DAYS=0 run ask_stale_skips
  assert_output ''
  run grep -c '^agent-ask' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  stub notes '[[ " $* " == *" tag "* ]] && exit 1; exec notes-real "$@"'
  DISPATCH_STALE_MAX=1 run ask_stale_skips
  assert_success
  assert_output --partial 'ask_stale_skips: could not gate game agent row sx-1 on ask ask-1'
  grep -q '^agent-ask cancel ask-1' "$NOTES_FIXTURE/calls.log" || fail "ask not cancelled"
  run grep -c '^agent-ask post' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # the cap is the day's: the failed try counted, so a second pass today tries nothing
  DISPATCH_STALE_MAX=1 run ask_stale_skips
  assert_output ''
  run grep -c '^agent-ask post' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "candidates: a hold's --scope skips a row of any project whose work lands there, and a grant passes it; suggest says why (ar-4187)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  project game beta "$SANDBOX/repos/game"
  project app alpha "$SANDBOX/repos/app"
  row game agent gm-1 "- [ ] fix(game): the score is wrong $T <!-- id:gm-1 -->"
  row app agent ap-1 "- [ ] fix(app): tune game/tools/build in the game repo $T <!-- id:ap-1 -->"
  row app agent ap-2 "- [ ] fix(app): a new page $T <!-- id:ap-2 -->"
  row app agent ap-3 "- [ ] fix(app): the ci-runner-governor in infra lends $T <!-- id:ap-3 -->"
  row app agent ap-4 "- [ ] fix(app): apps/ci-runner-governor again #of/ap-9 $T <!-- id:ap-4 -->"
  row app agent ap-5 "- [ ] fix(app): our own ci-runner-governor page $T <!-- id:ap-5 -->"
  row app agent ap-6 "- [ ] fix(app): edit apps/ci-runner-governor/main.go $T <!-- id:ap-6 -->"
  "$REPO_ROOT/.local/bin/agent-hold" set lock --kind resource --by coordinator --scope 'game' "the human locked game"
  "$REPO_ROOT/.local/bin/agent-hold" set gov --kind resource --by coordinator --scope 'infra:apps/ci-runner-governor' "governor"
  "$REPO_ROOT/.local/bin/agent-hold" grant gov ap-9
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'ap-2,ap-4,ap-5'
  run cmd_suggest --json
  assert_success
  b() { jq -r --arg k "$1" 'select(.key == $k) | .blocked | join("; ")' <<<"$output"; }
  assert_equal "$(b gm-1)" 'held by the lock hold, whose scope game its work lands in (agent-hold show lock)'
  assert_equal "$(b ap-1)" 'held by the lock hold, whose scope game its work lands in (agent-hold show lock)'
  assert_equal "$(b ap-3)" 'held by the gov hold, whose scope infra:apps/ci-runner-governor its work lands in (agent-hold show gov)'
  assert_equal "$(b ap-6)" 'held by the gov hold, whose scope infra:apps/ci-runner-governor its work lands in (agent-hold show gov)'
}
