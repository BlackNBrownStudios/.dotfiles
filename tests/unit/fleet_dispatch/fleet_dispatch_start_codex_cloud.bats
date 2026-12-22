#!/usr/bin/env bats
# fleet-dispatch, `start` on gateway, codex and cloud sessions, a fleet worker host, and harness-ready.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 54 (estimated at 2 s a test; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "an opencode harness with no config_dir keeps ~/.config/opencode: no isolation env on its launch" {
  harness_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness opencode --model qwen
  assert_success
  assert_called 'opencode run'
  assert_not_called 'OPENCODE_CONFIG_DIR'
  assert_not_called 'OPENCODE_DISABLE_PROJECT_CONFIG'
}

@test "a source with no room, and a harness with no source, both refuse the start" {
  harness_ready
  src_shut eval 'eval: its pool lazer is spent or inside its reserve'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness opencode --model sonnet
  assert_failure
  assert_output --partial 'opencode has no room: eval: its pool lazer is spent'
  harness_set 'del(.harnesses.opencode.source)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness opencode --model sonnet
  assert_failure 2
  assert_output --partial 'harness opencode has no source'
  assert_not_called 'wt new'
}

@test "an opencode brief reads the skill and carries its own closing rules, not the ones for a watched pane" {
  harness_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness opencode --model sonnet
  assert_success
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it'
  assert_called 'pr=<owner/repo#N>'
  assert_called 'Run agent-land in the foreground'
  assert_not_called '/one-shot Fix'
  # blocked on the human: file the ask on the item and stop, never "ask it here" in a pane nobody watches
  assert_called 'agent-ask post --task fix-menu (your recommendation in --recommend) and stop'
  assert_not_called 'ask it here'
}

@test "--harness claude-lazer runs the wrapper on the eval key with the queue tag, off the account" {
  harness_ready
  stub claude-acct 'echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness claude-lazer --model sonnet
  assert_success
  assert_called 'env -u CLAUDE_CONFIG_DIR -u LITELLM_MASTER_KEY CLAUDE_LAZER_KEY='
  mask_sid "$NOTES_FIXTURE/calls.log"
  assert_called 'AGENT_HARNESS=claude-lazer ANTHROPIC_CUSTOM_HEADERS=x-litellm-tags:\ queue:fix-menu claude-lazer --model sonnet --session-id SID --permission-mode bypassPermissions'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane eval --by human --picked sonnet --ran sonnet --harness claude-lazer'
  assert_not_called 'claude-acct pick'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" account)" 'claude-lazer eval'
}

@test "a queue item's resume drops the same tools; a resume of a conversation no item lists keeps every one" {
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  started_item fix-menu default:other
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-menu
  assert_success
  assert_called 'claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode plan --allow-dangerously-skip-permissions --resume abc-123'
  transcript def-456 '{"permissionMode":"plan"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s2 \
    --cwd "$SANDBOX/repos/game" --resume def-456
  assert_success
  assert_called "-c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode plan --allow-dangerously-skip-permissions --resume def-456"
}

@test "a claude --resume reopens under the same profile" {
  sandbox_ready
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  export DISPATCH_SANDBOX_PROFILE=lane
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game \
    --server default --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "env -u GH_TOKEN -u GITHUB_TOKEN $(printf %q "$REPO_ROOT/.local/src/agent-run/sandbox-hold") claude --settings "
  assert_called '--permission-mode bypassPermissions --resume abc-123'
}

@test "an item queued with --agent and a model starts on them with no flags" {
  harness_ready
  agent-queue add --project game --slug by-field --agent opencode --priority high "Fix it" >/dev/null
  agent-queue set by-field model=sonnet >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item by-field
  assert_success
  assert_called 'opencode run --standalone'
}

@test "a claude start is unchanged: no eval log, no gateway read; it claims the id it launches with" {
  harness_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  sid=$(grep -o -- '--session-id [0-9a-f-]*' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d' ' -f2)
  [ -n "$sid" ] || fail "no session id in the launch"
  mask_sid "$NOTES_FIXTURE/calls.log"
  assert_called "claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode bypassPermissions \$'/one-shot Fix"
  assert_not_called 'curl'
  assert_not_called 'lane eval'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" account) $(qfield "$f" sessions)" "claude main $sid"
}

@test "gateway starts refuse what would mislabel or overspend, and the item stays queued" {
  harness_ready
  refuses() { local want="$1"; shift; run "$REPO_ROOT/.local/bin/fleet-dispatch" start "$@"; assert_failure; assert_output --partial "$want"; }
  refuses 'unknown harness: nope' --item fix-menu --harness nope --model sonnet
  refuses 'has no model opus' --item fix-menu --harness claude-lazer --model opus
  refuses 'needs --model' --item fix-menu --harness opencode
  refuses '--harness needs --item' --project game --harness opencode --model sonnet
  refuses 'a resume stays on what it ran' --resume abc --harness opencode --model sonnet
  agent-queue add --project game --slug planned --mode plan --priority high "Think" >/dev/null
  refuses 'cannot wait on a plan' --item planned --harness opencode --model sonnet
  rm "$DISPATCH_HARNESSES"
  refuses 'no harness map' --item fix-menu --harness opencode --model sonnet
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "a refused item left the queue"
}

# A plan-billed harness: claude-acct room --source codex says whether the ChatGPT plan has use left.
@test "--harness codex runs agent-codex on the plan login, gated by room and not the gateway, with a headless brief" {
  harness_ready
  # An item's effort (a canary lane's) reaches codex as a config override; agent-queue takes only a word.
  run agent-queue set fix-menu 'effort=high;x'
  assert_failure
  assert_output --partial 'effort is a word'
  agent-queue set fix-menu effort=high >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_success
  assert_called 'claude-acct room --source codex'
  assert_not_called 'curl'
  assert_called 'AGENT_QUEUE_ITEM=fix-menu env -u LITELLM_MASTER_KEY -u OPENAI_API_KEY -u CODEX_API_KEY timeout 120m agent-codex run -m gpt-6.1-sol --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust'
  assert_called '--skip-git-repo-check -c model_reasoning_effort=high'
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it'
  assert_called 'Run agent-land in the foreground'
  assert_not_called '/one-shot Fix'
  # the brief runs final-pass and skips only the steps a headless run has no way to do
  assert_called 'Run final-pass (~/.claude/skills/final-pass/SKILL.md) on the diff before the PR opens; skip only its /simplify call.'
  assert_not_called 'Skip wind-down (this run ends when you stop) and any step'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" model) $(qfield "$f" account)" 'codex sol codex'
}

@test "a cloud-ok item starts as a cloud session with no --harness: claude-cloud-run on the claude account, a self-contained brief, no model-lane" {
  cloud_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-fix
  assert_success
  assert_called 'AGENT_QUEUE_ITEM=cloud-fix env -u CLAUDE_CONFIG_DIR CLOUD_TIMEOUT_MIN=90 claude-cloud-run cloud-fix acme/game'
  assert_called 'The PR body carries the line "Item: cloud-fix"'
  assert_not_called '/one-shot'
  assert_not_called 'model-lane'
  assert_not_called 'curl'
  f=$(qitem running cloud-fix)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" model) $(qfield "$f" account)" 'claude-cloud cloud main'
}

@test "a cloud-ok item with no room on the plan stays queued, as a local one would" {
  cloud_ready
  stub claude-acct '[ "$1" = room ] && { echo "{\"pick\":null,\"why\":\"no account has room\"}"; exit 0; }; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-fix
  assert_failure
  assert_output --partial 'claude-cloud has no room'
  [ -n "$(qitem queued cloud-fix)" ] || fail "the item left the queue"
}

@test "an item without cloud-ok never routes to a cloud session" {
  cloud_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_not_called 'claude-cloud-run'
  assert_called 'claude --model'
  assert_equal "$(qfield "$(qitem running fix-menu)" agent)" claude
}

@test "a cloud session refuses a plan item, a tier 3 item and a repo off GitHub, and the item stays queued" {
  cloud_ready
  agent-queue add --project game --slug cloud-plan --mode plan --tags cloud-ok "Think" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-plan --harness claude-cloud
  assert_failure
  assert_output --partial 'cannot wait on a plan'
  agent-queue add --project game --slug cloud-t3 --tags 'cloud-ok tier3' "Fix the gate" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-t3
  assert_failure
  assert_output --partial 'is tier 3'
  git -C "$SANDBOX/repos/game" remote set-url origin git@forge.example:acme/game.git
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-fix
  assert_failure
  assert_output --partial 'no GitHub repo for a cloud session'
  for k in cloud-plan cloud-t3 cloud-fix; do [ -n "$(qitem queued "$k")" ] || fail "$k left the queue"; done
  assert_not_called 'claude-cloud-run'
}

@test "a cloud-ok item that names a model, or a start with --model, stays on a local claude" {
  cloud_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cloud-fix --model opus
  assert_success
  assert_not_called 'claude-cloud-run'
  assert_called 'claude --model opus'
}

@test "codex refuses a spent plan, and the item stays queued" {
  harness_ready
  src_shut codex 'codex: its week is spent'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_failure
  assert_output --partial 'codex has no room: codex: its week is spent'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "a refused item left the queue"
}

# P6: a headless harness that resumes runs a plan item's plan stage: the plan goes to the human as an
# approval ask, and the answer resumes the thread. One that does not resume is still refused.
@test "codex runs a plan item's plan stage, posted as an approval ask on the item; without resume it is refused" {
  harness_ready
  agent-queue add --project game --slug planned --mode plan --priority high "Think it through" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item planned --harness codex --model sol
  assert_success
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_called 'This is a plan item: plan first, and change nothing in any repo until the human approves the plan. Write it to ~/.claude/plans/planned.md'
  assert_called 'agent-ask post --kind approval'
  assert_called 'Post it with --task planned and stop: reap puts the item back on its board row behind the ask'
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it'
  [ -n "$(qitem running planned)" ] || fail "the plan item did not start"
  # A decided plan item that cannot resume (no rollout) builds on the decision, never plans again.
  : > "$NOTES_FIXTURE/calls.log"
  stub agent-ask "[ \"\$1\" = decision ] || exit 0; exec '$REPO_ROOT/.local/bin/agent-ask' \"\$@\""
  agent-queue add --project game --slug decided --mode plan --priority high "Think it through" >/dev/null
  sed -i '1a tags: ask:pl1' "$(qitem queued decided)"
  # The ask the item waited on is answered, so its hold is clear (start refuses a held item).
  mkdir -p "$HOME/.agent/asks/game"
  printf 'id: pl1\nquestion: Approve the plan for decided?\nstatus: answered\nanswer: approve\nanswered_by: human\n' > "$HOME/.agent/asks/game/pl1.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item decided --harness codex --model sol
  assert_success
  assert_called 'whose plan, ~/.claude/plans/decided.md, the human has decided on below: build it if they approved it'
  assert_not_called 'plan first'
  # Negative control: the same map without resume refuses it, as paid and opencode are.
  harness_set '.harnesses.codex |= del(.resume)'
  agent-queue add --project game --slug planned2 --mode plan --priority high "Think again" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item planned2 --harness codex --model sol
  assert_failure
  assert_output --partial 'codex runs to its end and cannot wait on a plan'
  [ -n "$(qitem queued planned2)" ] || fail "a refused plan item left the queue"
}

@test "a queued codex item whose last run hit the limit resumes its thread on its salvage branch, with a brief that says so" {
  harness_ready
  codex_ran fix-menu th-1 "salvage/fix-menu@0123456789abcdef0123456789abcdef01234567"
  agent-queue set fix-menu end_reason=limit >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_success
  assert_called 'timeout 120m agent-codex resume --salvage salvage/fix-menu@0123456789abcdef0123456789abcdef01234567 th-1 -m gpt-6.1-sol --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust --skip-git-repo-check '
  assert_not_called '--color never'
  assert_called "usage limit, and the plan has room again"
  assert_called 'holds the work your last run left, checked out at 0123456789abcdef0123456789abcdef01234567 (on salvage/fix-menu on origin)'
  assert_called 'agent-ask post --task fix-menu'
  assert_not_called 'Read ~/.claude/skills/one-shot/SKILL.md'
  f=$(qitem running fix-menu)
  [ -z "$(qfield "$f" end_reason)" ] || fail "a new run kept the last run's end_reason"
}

@test "an answered ask resumes the codex thread with the decision; a PR, a canary or a lost rollout starts cold" {
  harness_ready
  stub agent-ask "[ \"\$1\" = decision ] || exit 0; exec '$REPO_ROOT/.local/bin/agent-ask' \"\$@\""
  codex_ran fix-menu th-2
  sed -i '1a tags: ask:abc' "$(qitem queued fix-menu)"   # requeued behind ask abc, now answered
  mkdir -p "$HOME/.agent/asks/game"
  printf 'id: abc\nquestion: Ship it?\noptions: a|b\noption_notes: ship it|hold it\nstatus: answered\nanswer: a\nanswered_by: human\n' > "$HOME/.agent/asks/game/abc.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_success
  assert_called 'agent-codex resume th-2 -m gpt-6.1-sol'
  assert_called 'The human already decided this in ask abc, so follow it: Ship it? Answer: a (ship it)'
  assert_called 'stopped before the item closed, and this run takes it up'
  assert_called 'Your last run left no work the trunk lacks: start from the current directory'
  # Negative controls: an item with a PR goes to fix-ci, a canary is scored fresh, a lost rollout has nothing to resume.
  for k in pr canary lost; do
    : > "$NOTES_FIXTURE/calls.log"
    agent-queue add --project game --slug "c-$k" --priority high "Fix the $k" >/dev/null
    codex_ran "c-$k" "th-$k"
    case $k in
      pr) agent-queue set c-pr pr=acme/game#7 >/dev/null ;;
      canary) agent-queue set c-canary from=canary tags=canary >/dev/null ;;
      lost) rm "$HOME"/.codex/sessions/2026/11/09/*-th-lost.jsonl ;;
    esac
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item "c-$k" --harness codex --model sol
    assert_success
    assert_called 'agent-codex run -m gpt-6.1-sol'
    assert_not_called 'agent-codex resume'
  done
}

@test "an item another harness ran, or ran last, is never resumed on codex; a claude start of salvaged work is told where it is" {
  harness_ready
  codex_ran fix-menu th-3 "salvage/fix-menu@abc123"
  agent-queue set fix-menu agent=opencode >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_success
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_not_called 'agent-codex resume'
  assert_called 'An earlier run of this item left its unfinished work on branch salvage/fix-menu at abc123 on origin: start from it'
}

@test "start --resume takes up a codex item's last thread in --cwd; a stale id, a live run and a harness that cannot resume are refused" {
  harness_ready
  started_item cx lab:game-agent-1
  codex_ran cx th-4
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cx --resume th-old --session cx-again --cwd "$SANDBOX/repos/game"
  assert_failure
  assert_output --partial 'th-old is not the last codex thread of cx'
  codex_run cx
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item cx --resume th-4 --session cx-again --cwd "$SANDBOX/repos/game"
  assert_failure
  assert_output --partial 'the codex run of cx is still live'
  stub pgrep 'exit 1'
  tmux_script 'echo "tmux $*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" has-session "*) exit 1 ;; esac; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --resume th-4 --session cx-again --cwd "$SANDBOX/repos/game"
  assert_success
  assert_called 'new-session -d -P -F #{pane_id} -s cx-again'
  assert_called 'agent-codex resume th-4 -m gpt-6.1-sol'
  assert_not_called 'claude --resume'
  assert_equal "$(qfield "$(qitem running cx)" session)" lab:cx-again
}

@test "resume refuses an item that ran on a gateway harness that cannot resume" {
  harness_ready
  started_item gw-run lab:game-agent-1
  sed -i 's/^agent: claude/agent: opencode/' "$(qitem running gw-run)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item gw-run --resume abc
  assert_failure
  assert_output --partial 'ran on opencode, which cannot resume; --resume is for claude or a harness that resumes'
}

@test "start --host refuses what a worker cannot run" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50' true '[]' '[codex]'
  run cmd_start --host razer-laptop --project game --brief "$SANDBOX/b.md"
  assert_failure 2
  assert_output --partial 'starts a queued --item'
  agent-queue add --project game --slug x "x" >/dev/null
  run cmd_start --host nope --item x
  assert_failure 2
  assert_output --partial 'nope is not in the fleet roster'
  assert_not_called 'wt new'
  # A harness the worker does not list in fleet_harnesses; claude needs no listing.
  harness_ready; HARNESSES=$DISPATCH_HARNESSES
  agent-queue set x agent=paid model=glm >/dev/null
  run cmd_start --host razer-laptop --item x --harness paid --model glm
  assert_failure 2
  assert_output --partial 'x would run on paid, which razer-laptop does not list in fleet_harnesses'
  assert_not_called 'wt new'
  # A codex item that resumes a thread this machine's ~/.codex holds, though the worker lists codex.
  agent-queue add --project game --slug cx "cx" >/dev/null
  codex_ran cx 019a-thread
  run cmd_start --host razer-laptop --item cx
  assert_failure 2
  assert_output --partial 'cx resumes its last codex thread, which is on this machine; start it here, without --host'
  assert_not_called 'wt new'
}

# ar-3020: start --host took claude as there on every worker, and refused any start under a lane sandbox.
@test "start --host runs a harness only where the worker's kit has it, and a lane sandbox only where its kit has srt" {
  sandbox_ready
  worker '2.0 16 1 50' true '[]' '[codex]' 'codex'
  stub claude-acct 'echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"'
  agent-queue add --project game --slug w-one --priority high "Fix the menu" >/dev/null
  # Negative control: a claude item on a worker with no claude is refused, and stays queued.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item w-one --host razer-laptop
  assert_failure 2
  assert_output --partial 'w-one would run on claude, and razer-laptop has no claude it can run (fleet-dispatch kit there: codex)'
  assert_not_called 'wt new'
  [ -n "$(qitem queued w-one)" ] || fail 'the refused item left the queue'
  # A lane sandbox on a worker whose kit has claude but no srt: refused.
  worker '2.0 16 1 50' true '[]' '[codex]' 'claude codex'
  export DISPATCH_SANDBOX_PROFILE=lane
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item w-one --host razer-laptop
  assert_failure 2
  assert_output --partial "razer-laptop has no srt (fleet-dispatch kit there: claude codex), so it cannot hold lane sandbox 'lane'"
  assert_not_called 'wt new'
  # With srt there the same start goes to the worker, under the profile the worker builds.
  worker '2.0 16 1 50' true '[]' '[codex]' 'claude codex srt'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item w-one --host razer-laptop
  assert_success
  assert_called "exec env 'env' 'DISPATCH_SANDBOX_PROFILE=lane' 'DISPATCH_SANDBOX_GH_TOKEN_FILE=' 'fleet-dispatch' 'lane-sandbox' '$SANDBOX/repos/game'"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called "env -u GH_TOKEN -u GITHUB_TOKEN $(printf %q "$REPO_ROOT/.local/src/agent-run/sandbox-hold") claude --model"
  assert_called ' --settings '
  assert_equal "$(qfield "$(qitem running w-one)" host)" razer-laptop
  # A worker that does not answer is said as that, never as one with nothing in its kit.
  agent-queue add --project game --slug w-two --priority high "Fix the map" >/dev/null
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item w-two --host razer-laptop
  assert_failure 2
  assert_output --partial 'razer-laptop did not answer (fleet-dispatch kit there); w-two stays queued'
}

@test "kit: codex and opencode on PATH, srt when srt can hold a run, ghwf when the gh token holds the workflow scope" {
  local d="$SANDBOX/kitbin" t
  mkdir -p "$d"
  for t in codex srt bwrap socat; do printf '#!/bin/sh\nexit 0\n' > "$d/$t"; done
  chmod +x "$d"/*
  # the verb and the sandbox lib it bridges to need bash and uname, and nothing else, on the PATH it is given
  for t in bash uname dirname readlink cat; do ln -s "$(command -v $t)" "$d/$t"; done
  kit() { SANDBOX_SRT_NEEDS='srt bwrap socat' PATH=$d run "$REPO_ROOT/.local/bin/fleet-dispatch" kit; }
  kit
  assert_output 'codex srt'
  # Negative controls: a missing srt tool drops srt; opencode counts when there; claude needs the claude binary
  # on PATH and fleet-node finding every account signed in (the fleet-node answer is the machine's, so not driven here).
  rm "$d/socat"
  kit
  assert_output 'codex'
  rm "$d/codex"; cp "$d/srt" "$d/opencode"
  kit
  assert_output 'opencode'
  echo "$(date +%s) yes" > "$WORKFLOW_SCOPE_FILE"
  kit
  assert_output 'opencode ghwf'
}

@test "kit answers on a node with no settings registry (the fleet-agent image), where a pass stops at its conf" {
  export SETTINGS_REGISTRY="$SANDBOX/none/settings.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_success
  # negative control: a verb that reads its conf (dispatch.* settings lay over it) refuses the missing registry
  run "$REPO_ROOT/.local/bin/fleet-dispatch" status
  assert_failure 78
  assert_output --partial "cannot read the settings registry $SETTINGS_REGISTRY"
}

@test "host_runs: a worker runs a harness its kit has, past claude only one it lists ready, and under a lane sandbox only with srt" {
  HOST_KIT[w]='claude codex' HOST_HARN[w]=''
  run host_runs w claude; assert_success
  # Negative controls: codex is in the kit but not listed ready; a lane sandbox needs srt in the kit.
  run host_runs w codex; assert_failure
  HOST_HARN[w]=codex; run host_runs w codex; assert_success
  DISPATCH_SANDBOX_PROFILE=lane run host_runs w claude; assert_failure
  HOST_KIT[w]='claude codex srt'
  DISPATCH_SANDBOX_PROFILE=lane run host_runs w claude; assert_success
  HOST_KIT[w]=''; run host_runs w claude; assert_failure
}

@test "harness-ready: each named harness this machine runs as a fleet worker, else its name and why" {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  stub agent-codex 'exit 0'
  stub codex '[ ! -e "$NOTES_FIXTURE/codex.hang" ] || exit 124   # what timeout gives a login check that hangs
[ "$*" = "login status" ] && [ -e "$NOTES_FIXTURE/codex.login" ]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready paid codex opencode nope
  assert_success
  assert_output "$(printf '%s\n' paid 'codex: codex is not logged in here (codex login, as the human)' \
    'opencode: it is neither codex, agy nor an opencode harness with a config_dir, and a worker runs only those' "nope: $DISPATCH_HARNESSES has no nope")"
  # Codex runs on the worker's own ChatGPT login.
  touch "$NOTES_FIXTURE/codex.login"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready codex
  assert_output codex
  touch "$NOTES_FIXTURE/codex.hang"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready codex
  assert_output 'codex: codex login status did not answer in 10s'
  rm "$SANDBOX/paid.key"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready paid
  assert_output "paid: its key file $SANDBOX/paid.key is not readable"
  printf 'sk-paid\n' > "$SANDBOX/paid.key"; rm "$SANDBOX/eval-paid.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready paid
  assert_output "paid: its config $SANDBOX/eval-paid.json is not readable"
  # agy: its launcher, agent-agy and a lane sandbox, then a bounded /usage on the human's login. Both are
  # stubbed: the developer's own ~/.local/bin, on PATH here, may hold the real ones.
  stub agent-agy 'exit 0'
  harness_set '.harnesses.agy = {source: "agy", end_classifier: "agy", headless: true, timeout_min: 180, models: {flash: "gemini-3.8-flash-medium"}}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output 'agy: it names no lane sandbox, and a worker runs only a sandboxed harness'
  harness_set '.harnesses.agy.sandbox = "pub"'
  stub agy '[ ! -e "$NOTES_FIXTURE/agy.hang" ] || exit 124
[ "$*" != models ] || { printf "Fetching available models...\n  Gemini 3.8 Flash (Medium)\n  Gemini 4 Carbon (High)\n"; exit 0; }
[ "$*" = "--output-format json -p /usage" ]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output agy
  # a mapped id agy models no longer lists: one refusal that names it, not a start agy refuses (ar-7425); agy lists
  # display names, so the listed "Gemini 4 Carbon (High)" is the id gemini-4-carbon-high and no other effort
  harness_set '.harnesses.agy.models = {flash: "gemini-3.8-flash-medium", carbon: "gemini-4-carbon-medium"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output "agy: agy models does not list gemini-4-carbon-medium, which agy maps in harnesses.json: agy retired it, so every start would be refused; map its current id"
  # a list that matches none of the map is said as such, with what agy printed, not as every model retired
  harness_set '.harnesses.agy.models = {x: "gemini-9-x-medium"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output --partial "agy: agy models lists none of the models agy maps (gemini-9-x-medium): its list is empty or unreadable, or all of them are retired; it printed: Fetching available models..."
  harness_set '.harnesses.agy.models = {flash: "gemini-3.8-flash-medium", carbon: "gemini-4-carbon-high"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output agy
  touch "$NOTES_FIXTURE/agy.hang"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready agy
  assert_output 'agy: agy /usage did not answer in 20s: not signed in here? (agy, as the human)'
  # An srt on PATH that cannot start fails the harness with srt's own error (ar-3897, 2026-11-19).
  stub srt '[ "$1" = --settings ] && [ -s "$2" ] && [ "$3 $4" = "-- true" ] || exit 2
echo "node: error while loading shared libraries: libsimdjson.so.36" >&2; exit 127'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready paid
  assert_output "paid: lane sandbox 'pub' cannot hold paid: srt cannot start here (rc 127): node: error while loading shared libraries: libsimdjson.so.36"
}
