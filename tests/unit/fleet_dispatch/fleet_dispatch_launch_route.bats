#!/usr/bin/env bats
# fleet-dispatch, a start's launch env and sandbox, the briefs, route and fill-codex, hosts, focus and the pass order.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'


@test "a queue start drops CLAUDE_AUTO_DROP_TOOLS from the launch env, unless the task names one, ultracode or /loop, or it is empty" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug plain "fix the menu"
  agent-queue add --project game --slug uc "ultracode the importer"
  agent-queue add --project game --slug lp "/loop 5m check the deploy"
  agent-queue add --project game --slug wf "run a Workflow over the PRs"
  for s in plain uc lp wf; do start_session --item "$s" >/dev/null || fail "start $s"; done
  agent-queue add --project game --slug off "fix the footer" && CLAUDE_AUTO_DROP_TOOLS='' start_session --item off >/dev/null || fail "start off"
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  # The default is claude-telemetry.sh's, the one list every automated start reads.
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=plain AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode"
  [ "$(grep -c -- --disallowedTools "$NOTES_FIXTURE/cmds.log")" -eq 1 ] || fail "only plain drops tools: $(cat "$NOTES_FIXTURE/cmds.log")"
  assert_line --index 4 --partial "AGENT_QUEUE_ITEM=off AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --session-id SID --permission-mode"
  # A value that is not a list of tool names never reaches the command line.
  agent-queue add --project game --slug bad "fix the header" >/dev/null
  CLAUDE_AUTO_DROP_TOOLS='Bash(rm:*);x' run start_session --item bad
  assert_output --partial 'CLAUDE_AUTO_DROP_TOOLS is not a comma list of tool names'
  [ "$(grep -c -- --disallowedTools "$NOTES_FIXTURE/cmds.log")" -eq 1 ] || fail "a bad list reached the command line"
  # With the file that holds the list gone, a start says so and drops none.
  rm "$HOME/.config/shared-hooks/claude-telemetry.sh"
  agent-queue add --project game --slug gone "fix the sidebar" >/dev/null
  run start_session --item gone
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
  for s in ci art wfs wf; do start_session --item "$s" >/dev/null || fail "start $s"; done
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=ci AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  assert_line --index 1 --partial "AGENT_QUEUE_ITEM=art AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  assert_line --index 2 --partial "AGENT_QUEUE_ITEM=wfs AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID"
  # Negative control: the tool named as a word keeps every tool.
  assert_line --index 3 --partial "AGENT_QUEUE_ITEM=wf AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --session-id SID"
}


@test "with no DISPATCH_SANDBOX_PROFILE a start has no --settings and keeps the ambient GitHub token (control)" {
  sandbox_ready
  agent-queue add --project game --slug open "fix the menu"
  start_session --item open >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial '--settings'
  refute_output --partial 'GH_TOKEN'
}


@test "a sandboxed start passes the profile with every hard gate forced on, the git common dir writable, and no GitHub token" {
  sandbox_ready
  export DISPATCH_SANDBOX_PROFILE=lane
  agent-queue add --project game --slug closed "fix the menu"
  start_session --item closed >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'AGENT_QUEUE_ITEM=closed '
  assert_output --partial "env -u GH_TOKEN -u GITHUB_TOKEN '$AGENT_CORE' sandbox hold claude --model opus"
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
  export DISPATCH_SANDBOX_PROFILE=lane DISPATCH_SANDBOX_GH_TOKEN_FILE="$SANDBOX/lane.token"
  agent-queue add --project game --slug tok "fix the menu"
  start_session --item tok >/dev/null || fail "start"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial "GH_TOKEN=\"\$(tr -d '[:space:]' < '$SANDBOX/lane.token')\" env -u GITHUB_TOKEN '$AGENT_CORE' sandbox hold claude --model opus"
  refute_output --partial 'scoped-token'
  # The pane's shell can read it that way.
  run sh -c "$(grep -om1 'GH_TOKEN=.* env -u GITHUB_TOKEN' "$NOTES_FIXTURE/cmds.log") printenv GH_TOKEN"
  assert_output scoped-token
  # An unreadable token file refuses the start.
  export DISPATCH_SANDBOX_GH_TOKEN_FILE="$SANDBOX/missing"
  agent-queue add --project game --slug tok2 "fix the footer"
  run start_session --item tok2
  assert_failure
  assert_output --partial 'is not a readable, non-empty file'
}


@test "a missing or malformed profile refuses the start: wt never runs and the item stays queued (negative control)" {
  sandbox_ready
  agent-queue add --project game --slug nope "fix the menu"
  export DISPATCH_SANDBOX_PROFILE=absent
  run start_session --item nope
  assert_failure
  assert_output --partial 'Refusing to run unsandboxed'
  assert_output --partial 'nothing started'
  printf '{"sandbox": {"filesystem": {"allowWrite": "~/.agent"}}}\n' > "$AGENTCTL_SANDBOX_DIR/bad.json"
  export DISPATCH_SANDBOX_PROFILE=bad
  run start_session --item nope
  assert_failure
  assert_output --partial 'not a valid profile'
  [ ! -e "$NOTES_FIXTURE/cmds.log" ] || fail "a session started without the sandbox it asked for"
  [ -n "$(qitem queued nope)" ] || fail "the item left the queue"
}


@test "a start on a harness that cannot enforce the profile is refused, not run open" {
  harness_ready
  sandbox_ready
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  export DISPATCH_SANDBOX_PROFILE=lane
  agent-queue add --project game --slug cx "fix the menu"
  run start_session --item cx --harness codex --model sol
  assert_failure 2
  assert_output --partial "cannot enforce lane sandbox 'lane'"
  assert_not_called 'wt new'
}



@test "item_brief: a measure-only item, by its measure tag or a headline opening with re-measure, closes on proof, never a PR (ar-1079)" {
  project game beta "$SANDBOX/repos/game"
  it='{"slug": "ar-793", "mode": "oneshot", "project": "agent-runtime", "title": "perf(claude): re-measure Claude Code startup after the ar-491 fix", "task": "Re-measure startup.", "type": "perf", "row": "game:ar-793", "owner": "agent"}'
  run item_brief "$it"
  assert_line --index 0 'Re-measure startup.'
  assert_output --partial 'a measure row: it ends on live proof, never a PR or agent-land'
  refute_output --partial '/one-shot'
  refute_output --partial 'red-fix gate'
  tagged='{"slug": "m", "mode": "oneshot", "project": "agent-runtime", "title": "perf(ci): the 24h numbers after #812", "task": "Read the window.", "type": "perf", "tags": "measure", "owner": "agent"}'
  run item_brief "$tagged"
  assert_line --index 0 'Read the window.'
  assert_output --partial 'a measure row: it ends on live proof'
  # Negative control: a perf fix that only names a measured number is still a /one-shot that lands a PR.
  run item_brief '{"slug": "p", "mode": "oneshot", "project": "agent-runtime", "title": "perf(ci): settle burst slots on measured load", "task": "Settle slots.", "type": "perf", "owner": "agent"}'
  assert_line --index 0 --partial '/one-shot'
}


@test "item_brief: an item with no PR names none, so its session is never told to check out PR null" {
  it() { jq -cn --argjson x "$1" '{slug: "a", mode: "oneshot", title: "plain task", task: "plain task"} + $x'; }
  run item_brief "$(it '{"pr": null}')"
  assert_success
  refute_output --partial 'already opened'
  refute_output --partial 'null'
  run item_brief "$(it '{}')"
  refute_output --partial 'already opened'
  run item_brief "$(it '{"pr": "o/game#12"}')"
  assert_output --partial 'already opened o/game#12'
  run item_brief "$(it '{"open_pr": "o/.dotfiles#7"}')"
  assert_output --partial 'already opened o/.dotfiles#7'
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


# P239d: the route-place cases moved to Rust with the bash: routing.rs a_headless_harness_takes_no_excluded_kind_and_none_when_the_list_is_unread
# and an_item_whose_own_harness_refuses_it_for_what_it_is_is_lasting.

@test "a start and a resume of its session name the pinned Opus and Sonnet models, the human's own resume names none, and a bad id starts nothing (ar-11600)" {
  local sid=0a0a0a0a-0000-4000-8000-000000000001
  start() { run "$REPO_ROOT/.local/bin/fleet-dispatch" store claude-start --cwd "$SANDBOX" --model opus --account '' "${@:2}" <<<"{\"slug\": \"pin\", \"task\": \"fix it\"$1}"; }
  start ''
  assert_success
  assert_line --index 0 --partial "${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus"
  start ', "origin": "run"' --resume "$sid"
  assert_success
  assert_line --index 0 --partial "${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus"
  # A dispatch.OPUS_MODEL window moves the Opus pin alone; past its end a start is back on the conf line (ar-5419).
  local now; now=$(date +%s)
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  printf 'dispatch.OPUS_MODEL|claude-opus-5-6|%s|%s|test\n' "$((now - 3600))" "$((now + 3600))" > "$SETTINGS_OVERRIDES"
  start ''
  assert_success
  assert_line --index 0 --partial "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-6 ANTHROPIC_DEFAULT_SONNET_MODEL=claude-sonnet-5-5 "
  printf 'dispatch.OPUS_MODEL|claude-opus-5-6|%s|%s|test\n' "$((now - 7200))" "$((now - 3600))" > "$SETTINGS_OVERRIDES"
  start ''
  assert_success
  assert_line --index 0 --partial "$PINNED_ENV"
  # Negative controls: the human's own conversation (no start gave its item an origin), and no conf line.
  start '' --resume "$sid"
  assert_success
  refute_output --regexp '(OPUS|SONNET)_MODEL='
  dispatch_conf DISPATCH_OPUS_MODEL= DISPATCH_SONNET_MODEL=
  start ''
  assert_success
  refute_output --regexp '(OPUS|SONNET)_MODEL='
  dispatch_conf DISPATCH_OPUS_MODEL=opus
  start ''
  assert_failure 78
  assert_output --partial "DISPATCH_OPUS_MODEL is 'opus', not a full Claude model id"
}


