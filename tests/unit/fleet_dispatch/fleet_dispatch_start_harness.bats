#!/usr/bin/env bats
# fleet-dispatch, `start` on a harness: opencode, sandboxed, agy and trainee runs, run results and direct lands.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 42 (estimated at 2 s a test; tests/shard.sh reads it until main's table lists this file)

load 'common'

# agy_ready -- an allowlisted agy harness in lane sandbox "pub" (which masks ~/), its stubbed agy on
# PATH, and fix-menu a canary of it.
agy_ready() {
  harness_ready
  harness_sandboxed paid
  harness_set '.harnesses.agy = {source: "agy", end_classifier: "agy", headless: true, timeout_min: 180, projects: ["game"], sandbox: "pub", models: {flash: "gemini-3.8-flash-medium"}}'
  export SANDBOX_AGY_STATE="$HOME/.gemini/antigravity-cli"
  mkdir -p "$SANDBOX_AGY_STATE"
  stub agy '[ "$*" != models ] || echo "Gemini 3.8 Flash (Medium)"'   # the start runs only its /usage and models checks; ~/.local/bin, on PATH here, may hold the real one
  cp "$REPO_ROOT/.local/bin/agent-agy" "$SANDBOX/bin/agent-agy"   # copied, never linked (helpers/sandbox.bash)
  mkdir -p "$SANDBOX/src/agent-run/harnesses" && ln -sf "$REPO_ROOT/.local/src/agent-run/harnesses/agy.sh" "$SANDBOX/src/agent-run/harnesses/agy.sh"   # agent-agy sources it for agy_tmp_prune
  mkdir -p "$HOME/.local/lib" && cp "$REPO_ROOT/.local/lib/agy-result.jq" "$HOME/.local/lib/agy-result.jq"   # item-end reads it at its default path
  canary_item fix-menu c-7
  git init -q "$SANDBOX/repos/game"
}

# trainee_start_ready -- paid sandboxed and allowlisted to game, a trainee lane naming it (model-lane
# trainee), and t-one, a one-point tier-1 row.
trainee_start_ready() {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.projects = ["game"] | .harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  trainee_repo "$SANDBOX/repos/game"
  sonnet_lane
  export TRAINEE_LANE='{"candidates":[{"harness":"paid","model":"glm"}],"points":1,"reviewer":"opus","reviewer_model":"opus"}'
  agent-queue add --project game --slug t-one --priority high --tags tier1 "Fix the menu title #pts/1" >/dev/null
}

@test "--harness opencode launches a standalone run on the overlay, claims its session and logs under eval" {
  harness_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness opencode --model qwen
  assert_success
  assert_called 'env -u LITELLM_MASTER_KEY claude-acct scope timeout 180m opencode run --standalone --auto --session ses_eval'
  assert_called '--title fix-menu --model litellm/code\ \(qwen-3-coder\) --agent build'
  assert_called 'OPENCODE_CONFIG='
  assert_called '</dev/null'
  assert_not_called 'claude --model'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane eval --by human --picked qwen --ran qwen --harness opencode'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" model) $(qfield "$f" account) $(qfield "$f" lane_run)" 'opencode qwen eval run-9'
  grep -q 'ses_eval' <<<"$(qfield "$f" sessions)" || fail "the run's session id is not on the item"
  grep -qF "$(qfield "$f" sessions | tr -d '[] ' | cut -d, -f1)" "$NOTES_FIXTURE/calls.log" || fail "claimed id is not the launched one"
}

@test "--harness paid runs opencode on its own overlay and asks for room on the paid source, not the eval one" {
  harness_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_success
  assert_called "OPENCODE_CONFIG=$(printf %q "$SANDBOX/eval-paid.json")"
  assert_called '--model litellm/reasoning\ \(glm-5.3\)'
  # with the gateway's name of the model, whose route budget the source's key budget does not show
  assert_called 'claude-acct room --source paid --model reasoning (glm-5.3)'
  assert_not_called 'room --source eval'
  # dispatch reads no budget itself: claude-acct is the one reader of a key
  assert_not_called 'curl'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" model) $(qfield "$f" account)" 'paid glm paid'
}

@test "--harness paid refuses once its source has no room, and starts nothing" {
  harness_ready
  src_shut paid 'paid: its key is spent'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure
  assert_output --partial 'paid has no room: paid: its key is spent'
  assert_not_called 'opencode run'
}

@test "a hand --harness start of a private-project item on an allowlisted harness is refused before any room or launch" {
  harness_ready
  harness_set '.harnesses.paid.projects = ["dotfiles"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial "paid refuses fix-menu: it takes only dotfiles work (projects in $DISPATCH_HARNESSES), and this is game"
  assert_not_called 'claude-acct room'
  assert_not_called 'opencode run'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused item left the queue"
  # An unreadable list refuses too, never reads as "no list".
  harness_set '.harnesses.paid.projects = "dotfiles"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial 'not a list of project names'
}

@test "an allowlisted harness may start from a worktree of its item's repo, so a resume passes the cwd check; another repo, a nested one or a stray GIT_DIR does not" {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.projects = ["game"] | .harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  canary_item fix-menu c-1
  local repo="$SANDBOX/repos/game" other="$SANDBOX/other-repo"
  git init -q "$repo" && git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git init -q "$other" && git -C "$other" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git init -q "$repo/nested"
  git -C "$repo" worktree add -q "$SANDBOX/game-wt" -b wt-branch
  # Negative controls first: another repo, a repo nested in the item's, and an unrelated one under an inherited GIT_DIR.
  local bad
  for bad in "$other" "$repo/nested"; do
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm --cwd "$bad"
    assert_failure 2
    assert_output --partial "paid runs only in game's own repo, not $bad"
  done
  GIT_DIR="$repo/.git" run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm --cwd "$other"
  assert_failure 2
  assert_output --partial "paid runs only in game's own repo, not $other"
  assert_not_called 'opencode run'
  # A worktree of the item's own repo passes the check and starts.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm --cwd "$SANDBOX/game-wt"
  assert_success
  assert_called "OPENCODE_CONFIG_DIR=$(printf '%q' "$SANDBOX/oc-public")"
}

@test "an allowlisted harness starts only as opencode with a config_dir, in its item's own repo, so no private rule or repo reaches its run" {
  harness_ready
  # A projects list with no config_dir would load ~/.config/opencode (the private global rules,
  # agents and plugins): refused before any worktree is made.
  harness_set '.harnesses.paid.projects = ["dotfiles", "game"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial 'paid has a projects allowlist, so it must be an opencode harness with a config_dir'
  # Nor may a codex harness carry one, config_dir or not: its run would load ~/.codex.
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.codex.projects = ["game"] | .harnesses.codex.config_dir = $d'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_failure 2
  assert_output --partial 'codex has a projects allowlist, so it must be an opencode harness'
  # A hand --cwd cannot point an allowlisted harness at another repo than the item's own.
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.config_dir = $d'
  mkdir -p "$SANDBOX/client-repo"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm --cwd "$SANDBOX/client-repo"
  assert_failure 2
  assert_output --partial "paid runs only in game's own repo, not $SANDBOX/client-repo"
  assert_not_called 'opencode run'
  assert_not_called 'agent-codex'
  assert_not_called 'wt new'
  # In its own repo, with no lane sandbox, its shell could still read every private path: refused.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial 'paid has a projects allowlist, so it must name a lane sandbox (sandbox:)'
  assert_not_called 'opencode run'
  # Positive control: in its own repo, sandboxed, it starts, and no Claude Code or above-worktree rules load.
  harness_sandboxed paid
  canary_item fix-menu c-1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_success
  assert_called "OPENCODE_CONFIG_DIR=$(printf '%q' "$SANDBOX/oc-public") OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_PROJECT_CONFIG=1"
  [ -d "$SANDBOX/oc-public" ] || fail "the config_dir was not made"
}

@test "a sandboxed harness runs its opencode launch inside srt, under a cleared env, with the canary steps outside" {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.projects = ["game"] | .harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  ln -s "$SANDBOX/eval-paid.json" "$SANDBOX/paid-link.json"
  harness_set --arg c "$SANDBOX/paid-link.json" '.harnesses.paid.config = $c'
  canary_item fix-menu c-7
  git init -q "$SANDBOX/repos/game"
  export LITELLM_MASTER_KEY=sk-master
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_success
  run="$SANDBOX/oc-public/run" qr=$(printf %q "$SANDBOX/oc-public/run")
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log")
  # The canary oracle runs before and the score after, outside the sandbox; the run's line starts from env -i.
  # A start that fails skips the run and the score (the tree is not at base); the settings go either way.
  [[ "$line" == *":: trap rm\\ -f\\ "*"/srt-ses_eval"*".json EXIT; trap 'trap \"\" HUP TERM; pkill -HUP -s \$\$; exit 129' HUP TERM; [ -z \"\${ZSH_VERSION:-}\" ] || setopt no_bg_nice; exec 3<&0; { trap - INT QUIT; { canary_err=\$(fleet-bench canary start c-7 2>&1) && printf '%s\\n' \"\$canary_err\" || { fleet-dispatch canary-close fix-menu --no-start \"\$canary_err\"; false; }; } && { AGENT_QUEUE_ITEM=fix-menu claude-acct scope timeout 180m env -i "* ]] || fail "no canary start then env -i: $line"
  # The score is told the harness and model the start launched (a run ending in seconds scores before the item records them).
  # Why the session ended is written once to the item, read once the run is over where it ran; the score reads it from the item,
  # and keeps the run's own lines of the harness's log beside its canary log (run-log, ar-4133).
  [[ "$line" == *"; rc=\$?; { [ \$rc != 0 ] && fleet-dispatch run-oomed fix-menu @"*"; } || { fleet-dispatch record-end fix-menu paid ses_eval"*"; BENCH_CANARY_WRAP="*" BENCH_CANARY_HARNESS=paid BENCH_CANARY_MODEL=glm AGENT_QUEUE_ITEM=fix-menu BENCH_CANARY_RUN_LOG=fleet-dispatch\\ run-log\\ paid\\ ses_eval"*" fleet-bench canary score c-7 && fleet-dispatch canary-close fix-menu; }; tmux set-option -t \"\$TMUX_PANE\" @headless fix-menu 2>/dev/null; env -i "* ]] || fail "no canary score, then the replay, after: $line"
  [[ "$line" == *"TMPDIR=$qr/tmp CLAUDE_CODE_TMPDIR=$qr/tmp AGENT_QUEUE_ITEM=fix-menu "*"XDG_DATA_HOME=$qr/data "*" srt --settings $qr/srt-ses_eval"*".json -- opencode run --standalone"* ]] || fail "opencode is not inside srt: $line"
  # The config is named by its target, which the sandbox re-allows; a link inside a masked dir would not resolve.
  [[ "$line" == *"OPENCODE_CONFIG=$(printf %q "$SANDBOX/eval-paid.json") "* ]] || fail "config not by its target: $line"
  [[ "$line" != *LITELLM_MASTER_KEY* ]] || fail "the master key reached the line"
  # The settings: the profile's masks and hosts, strict; the worktree and config_dir writable; the
  # config, key and git common dir readable, the common dir not writable (the shared repo's refs).
  s=$(cat "$run"/srt-ses_eval*.json)
  assert_equal "$(jq -c .network <<<"$s")" '{"allowedDomains":["gw.test"],"deniedDomains":[],"strictAllowlist":true}'
  assert_equal "$(jq -c .filesystem.denyRead <<<"$s")" '["~/","/tmp"]'
  assert_equal "$(jq -c .filesystem.allowWrite <<<"$s")" "[\".\",\"$SANDBOX/oc-public\"]"
  jq -e --arg c "$SANDBOX/eval-paid.json" --arg k "$SANDBOX/paid.key" --arg g "$SANDBOX/repos/game/.git" '.filesystem.allowRead | index($c) and index($k) and index($g)' <<<"$s" >/dev/null || fail "config, key or git dir not readable: $s"
  # The checkout's .git sits in the writable cwd (here a plain clone's git dir), so it is denied.
  assert_equal "$(jq -c .filesystem.denyWrite <<<"$s")" "[\"$SANDBOX/repos/game/.git\"]"
  # The pane line as a shell runs it: a start that fails runs neither the session nor the score, and closes
  # the item with what it printed (ar-7427); the score runs its oracle (the code the model wrote) back
  # inside srt, under the cleared env.
  pane="$SANDBOX/pane" && mkdir -p "$pane"
  printf '#!/usr/bin/env bash\necho "fleet-bench $*" >> %q; [ "$2" != start ] || [ -z "${START_FAILS:-}" ] || { echo "canary: the tree has uncommitted changes" >&2; exit 1; }\n' "$pane/log" > "$pane/fleet-bench"
  printf '%s\n' '[ "$2" != score ] || bash -c "$BENCH_CANARY_WRAP \"\$@\"" oracle oracle-cmd' >> "$pane/fleet-bench"
  printf '#!/usr/bin/env bash\necho "srt ${*: -1} key=${LITELLM_MASTER_KEY:-none} tmp=$TMPDIR" >> %q\n' "$pane/log" > "$pane/srt"
  printf '#!/usr/bin/env bash\necho "%s $*" >> %q\n' timeout "$pane/log" > "$pane/timeout"
  printf '#!/usr/bin/env bash\necho "%s $*" >> %q\n' agent-queue "$pane/log" > "$pane/agent-queue"
  printf '#!/usr/bin/env bash\n[ "$1" != run-oomed ] || exit 1\n[ "$1" != run-result ] || echo "no queue item"\n[ "$1" != record-end ] && [ "$1" != canary-close ] || echo "fleet-dispatch $*" >> %q\n' "$pane/log" > "$pane/fleet-dispatch"
  chmod +x "$pane"/*
  run env START_FAILS=1 PATH="$pane:$PATH" bash -c "${line#* :: }"
  assert_failure 1
  assert_equal "$(cat "$pane/log")" "$(printf '%s\n' 'fleet-bench canary start c-7' 'fleet-dispatch canary-close fix-menu --no-start canary: the tree has uncommitted changes')"
  run ls "$run"; refute_output --partial srt-ses_eval
  : > "$pane/log"; PATH="$pane:$PATH" bash -c "${line#* :: }"
  # Then the replay: srt again, on the run's session id (the last argument).
  run cut -d' ' -f1-3 "$pane/log"
  assert_equal "$(head -n 6 <<<"$output")" "$(printf '%s\n' 'fleet-bench canary start' 'timeout 180m env' 'fleet-dispatch record-end fix-menu' 'fleet-bench canary score' 'srt oracle-cmd key=none' 'fleet-dispatch canary-close fix-menu')"
  [[ "$(sed -n 7p <<<"$output")" == "srt ses_eval"*" key=none" ]] || fail "no replay after the score: $output"
  grep -q '^fleet-dispatch record-end fix-menu paid ses_eval' "$pane/log" || fail "the end was not recorded on the item: $(cat "$pane/log")"
  grep -qx 'fleet-bench canary score c-7' "$pane/log" || fail "the score was given more than the task: $(cat "$pane/log")"
  grep -qF "tmp=$run/tmp" "$pane/log" || fail "the oracle's srt has no TMPDIR in the run dir: $(cat "$pane/log")"
  run ls "$run"; refute_output --partial srt-ses_eval
}

@test "an agy harness runs inside srt under a cleared env, its log kept outside it, the canary steps around it and its TUI after" {
  agy_ready
  export LITELLM_MASTER_KEY=sk-master
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness agy --model flash
  assert_success
  runs="$HOME/.agent/agy/runs" qr=$(printf %q "$HOME/.agent/agy/runs")
  line=$(grep -m1 'agy --output-format' "$NOTES_FIXTURE/calls.log")
  [[ "$line" == *"fleet-bench canary start c-7 2>&1) && printf '%s\\n' \"\$canary_err\" || { fleet-dispatch canary-close fix-menu --no-start \"\$canary_err\"; false; }; } && { AGENT_QUEUE_ITEM=fix-menu claude-acct scope timeout 180m agent-agy run --log $qr/agy_"*".jsonl -- env -i "* ]] || fail "no canary start, then agent-agy outside the jail: $line"
  [[ "$line" == *"TMPDIR=$qr/tmp CLAUDE_CODE_TMPDIR=$qr/tmp AGENT_QUEUE_ITEM=fix-menu AGENT_RUN_PAIR=agy:flash AGENT_RUN_SID=$(qfield "$(qitem running fix-menu)" sessions) srt --settings $qr/srt-agy_"*".json -- agy --output-format stream-json --dangerously-skip-permissions --model gemini-3.8-flash-medium -p "* ]] ||
    fail "agy is not inside srt, flags ahead of -p: $line"
  [[ "$line" != *LITELLM_MASTER_KEY* ]] || fail "the master key reached the line"
  # The settings: the profile's masks and hosts; the worktree, agy's state and the run's tmp writable, agy's
  # binary readable, and the run dir itself (the logs, the settings) left masked.
  s=$(cat "$runs"/srt-agy_*.json)
  assert_equal "$(jq -c .filesystem.denyRead <<<"$s")" '["~/","/tmp"]'
  assert_equal "$(jq -c .filesystem.allowWrite <<<"$s")" "[\".\",\"$SANDBOX_AGY_STATE\",\"$runs/tmp\"]"
  jq -e --arg b "$(realpath "$(command -v agy)")" '.filesystem.allowRead | index($b)' <<<"$s" >/dev/null || fail "agy's binary not readable: $s"
  # The pane line as a shell runs it: agy prints P1's success stream; agent-agy keeps it and the exit,
  # record-end reads the end from that log, onto the item, and the replay opens agy on the run's conversation.
  pane="$SANDBOX/pane" && mkdir -p "$pane"
  printf '#!/usr/bin/env bash\necho "fleet-bench $*" >> %q\n' "$pane/log" > "$pane/fleet-bench"
  printf '#!/usr/bin/env bash\necho "srt key=${LITELLM_MASTER_KEY:-none}" >> %q\nwhile [ "$1" != -- ]; do shift; done; shift; exec "$@"\n' "$pane/log" > "$pane/srt"
  printf '#!/usr/bin/env bash\nshift; exec "$@"\n' > "$pane/timeout"
  printf '#!/usr/bin/env bash\nif [ "$1" = --output-format ]; then cat %q; else echo "agy tui $*" >> %q; fi\n' \
    "$REPO_ROOT/tests/fixtures/harness-contract/agy-success.jsonl" "$pane/log" > "$pane/agy"
  printf '#!/usr/bin/env bash\necho "%s $*" >> %q\n' agent-queue "$pane/log" > "$pane/agent-queue"
  printf '#!/usr/bin/env bash\n[ "$1" != run-oomed ] || exit 1\n[ "$1" != record-end ] || exec %q "$@"\n[ "$1" != canary-close ] || echo "fleet-dispatch $*" >> %q\necho "no queue item"\n' "$REPO_ROOT/.local/bin/fleet-dispatch" "$pane/log" > "$pane/fleet-dispatch"
  chmod +x "$pane"/*
  FLEET_TOOL_STUBS="$pane" PATH="$pane:$PATH" bash -c "${line#* :: }" >/dev/null
  run cat "$pane/log"
  assert_line --index 0 'fleet-bench canary start c-7'
  assert_line --index 1 'srt key=none'
  assert_line --index 2 'agent-queue set fix-menu end_reason=stopped'
  assert_line --index 3 'fleet-bench canary score c-7'
  assert_line --index 4 'fleet-dispatch canary-close fix-menu'
  # It trusts the pane's own directory for that session alone, or it sits on agy's trust prompt (ar-12005).
  assert_line --index 6 "agy tui --settings {\"trustedWorkspaces\":[\"$PWD\"]} --conversation 8138a473-5239-47fc-afb9-b84f14384328"
  log=$(ls "$runs"/agy_*.jsonl)
  assert_equal "$(jq -r .event "$log" | sed -n '1p;$p' | tr '\n' ' ')" 'start exit '
  run ls "$runs"; refute_output --partial srt-agy_
}

@test "an agy harness starts only in a lane sandbox, and with a projects list only in one that masks ~/" {
  agy_ready
  harness_set 'del(.harnesses.agy.sandbox)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness agy --model flash
  assert_failure 2
  assert_output --partial "agy has a projects allowlist, so it must be an opencode harness with a config_dir, or an agy one whose lane sandbox masks ~/"
  harness_set 'del(.harnesses.agy.projects)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness agy --model flash
  assert_failure 2
  assert_output --partial "agy runs agy, which runs only in a lane sandbox"
  printf '%s\n' '{"sandbox": {"filesystem": {"denyRead": ["~/.ssh"], "allowWrite": []}, "network": {"allowedDomains": ["gw.test"]}}}' > "$AGENTCTL_SANDBOX_DIR/thin.json"
  harness_set '.harnesses.agy.projects = ["game"] | .harnesses.agy.sandbox = "thin"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness agy --model flash
  assert_failure 2
  assert_output --partial "an agy one whose lane sandbox masks ~/"
  assert_not_called 'wt new'
}

@test "a sandboxed harness refuses an item that is not a canary, a non-opencode harness holds no sandbox, and a missing srt starts nothing" {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.projects = ["game"] | .harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial 'paid runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:), a class promoted for it or a trainee row, and it carries no #pts/N (fix-menu)'
  # A canary tag without its task id is refused too: the score step would have nothing to score.
  agent-queue set fix-menu from=canary tags=canary >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure 2
  assert_output --partial 'takes only a canary item with its task id'
  canary_item fix-menu c-1
  harness_set '.harnesses.codex.sandbox = "pub"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness codex --model sol
  assert_failure 2
  assert_output --partial "codex names lane sandbox 'pub', which only an opencode or agy harness holds"
  export SANDBOX_SRT_NEEDS="srt no-such-tool-here"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --harness paid --model glm
  assert_failure
  assert_output --partial "lane sandbox 'pub' cannot hold paid: no-such-tool-here is not on PATH"
  assert_not_called 'opencode run'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the refused item left the queue"
}

@test "a trainee run is the sandboxed opencode run, then its review hand-off outside the sandbox however the run ends, with no canary steps" {
  trainee_start_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm
  assert_success
  assert_equal "$(qfield "$(qitem running t-one)" trainee)" paid:glm
  qr=$(printf %q "$SANDBOX/oc-public/run")
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log")
  [[ "$line" == *"{ trap - INT QUIT; { AGENT_QUEUE_ITEM=t-one claude-acct scope timeout 180m env -i "*" srt --settings $qr/srt-ses_eval"*".json -- opencode run --standalone"* ]] || fail "the run is not inside srt: $line"
  [[ "$line" == *" </dev/null; rc=\$?; { [ \$rc != 0 ] && fleet-dispatch run-oomed t-one @"*"; } || { fleet-dispatch trainee-review t-one; }; tmux set-option -t \"\$TMUX_PANE\" @headless t-one 2>/dev/null; "* ]] || fail "no review hand-off after the run: $line"
  [[ "$line" != *"fleet-bench canary"* ]] || fail "a trainee run carries canary steps: $line"
  # The brief: the task, and that the run leaves its edits uncommitted.
  [[ "$line" == *"Fix the menu title"* && "$line" == *"Do not commit, push or open a pull request"* ]] || fail "no trainee brief: $line"
  # The pane line as a shell runs it: the hand-off runs after a run that timed out too.
  pane="$SANDBOX/pane" && mkdir -p "$pane"
  printf '#!/usr/bin/env bash\necho "timeout $1" >> %q; exit 124\n' "$pane/log" > "$pane/timeout"
  printf '#!/usr/bin/env bash\n[ "$1" != run-oomed ] || exit 1\necho "fleet-dispatch $*" >> %q\n' "$pane/log" > "$pane/fleet-dispatch"
  chmod +x "$pane"/*
  PATH="$pane:$PATH" bash -c "${line#* :: }"
  assert_equal "$(cat "$pane/log")" "$(printf '%s\n' 'timeout 180m' 'fleet-dispatch trainee-review t-one' 'fleet-dispatch run-result t-one')"
}

# trainee_killed [rc] -- start t-one and run its pane line as a shell does, in a linked worktree (w) that holds the half
# diff a run that ended with rc (137, a kill) left, with the real fleet-dispatch as the tail.
trainee_killed() {
  local line m="$SANDBOX/main" pane="$SANDBOX/pane"
  trainee_start_ready
  "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm >/dev/null || fail "t-one did not start"
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log") || fail "no run was launched"
  git init -q "$m" && git -C "$m" -c user.name=t -c user.email=t@t commit -qm base --allow-empty
  w="$SANDBOX/wt" && git -C "$m" worktree add -q "$w" 2>/dev/null
  printf 'half\n' > "$w/menu.md"
  mkdir -p "$pane"
  printf '#!/usr/bin/env bash\nexit %s\n' "${1:-137}" > "$pane/timeout"
  printf '#!/usr/bin/env bash\nexec %q "$@"\n' "$REPO_ROOT/.local/bin/fleet-dispatch" > "$pane/fleet-dispatch"
  chmod +x "$pane"/*
  run env PATH="$pane:$PATH" bash -c "cd $(printf %q "$w") && ${line#* :: }"
}

# ar-11292: the tail is outside the run's agent scope, so it outlived the OOM kill and judged the half run before reap.
@test "a trainee run an OOM kill ended is not judged by its tail: no patch, redo or review, the item left running for reap" {
  kernel_oom opencode 't\x2done'
  trainee_killed
  assert_output --partial "run-oomed: an OOM kill ended t-one's run"
  refute_output --partial 'trainee-re'
  [ ! -e "$HOME/.local/state/agentctl/dispatch/trainee/t-one.patch" ] || fail "the half diff was saved for review"
  assert_equal "$(jq -r .state <<<"$(agent-queue show t-one --json)")" running
  assert_equal "$(cat "$w/menu.md")" half   # left for reap's wt archive
}

@test "negative control: a trainee run that ended clean is judged by its tail, whatever its scope lost to an OOM kill" {
  kernel_oom opencode 't\x2done'
  trainee_killed 0
  refute_output --partial 'run-oomed: an OOM kill'
  assert_output --partial 'trainee-review: t-one'
}

@test "negative control: a killed trainee run with no OOM kill on record is judged by its tail" {
  kernel_oom opencode 't\x2dother'
  trainee_killed
  refute_output --partial 'run-oomed: an OOM kill'
  assert_output --partial 'trainee-review: t-one'
  [ -e "$HOME/.local/state/agentctl/dispatch/trainee/t-one.patch" ] || fail "the tail did not save the diff: $output"
}

@test "a headless run's pane opens its transcript after its tail: the opencode TUI on its session, in the run's own jail and srt settings, no --auto; reap gets its record, and the settings go with the pane" {
  trainee_start_ready
  export LITELLM_MASTER_KEY=sk-master
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm
  assert_success
  run="$SANDBOX/oc-public/run" qr=$(printf %q "$SANDBOX/oc-public/run")
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log")
  sid=$(sed -E 's/.*opencode run --standalone --auto --session (ses_eval[0-9]+) .*/\1/' <<<"$line")
  [[ "$sid" == ses_eval* ]] || fail "no session id on the run: $line"
  # The run's env and srt prefix, and the replay's: the same words, plus only what the run left.
  # So the replay holds the jail (env -i), its own config_dir and no Claude Code or project rules
  # (the public-only rule), the run's data dir (its transcript) and the same srt settings.
  ran=${line#*claude-acct scope timeout 180m }; ran=${ran%% opencode run *}
  replay=${line#*; tmux set-option -t \"\$TMUX_PANE\" @headless t-one 2>/dev/null; }; replay=${replay%% opencode --standalone --session *}
  assert_equal "${replay/ AGENT_RUN_RESULT=\"\$(fleet-dispatch run-result t-one 2>\/dev\/null)\"/}" "$ran"
  [[ "$ran" == "env -i "*" OPENCODE_CONFIG_DIR=$(printf %q "$SANDBOX/oc-public") OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_PROJECT_CONFIG=1 XDG_DATA_HOME=$qr/data "*" AGENT_RUN_PAIR=paid:glm srt --settings $qr/srt-$sid.json --" ]] || fail "the run is not in its jail: $ran"
  [[ "$line" == *" opencode --standalone --session $sid; }; } <&3 3<&- & trap '' INT QUIT; wait \$!" ]] || fail "the replay does not open the run's session last: $line"
  [[ "${line#*@headless}" != *--auto* && "$line" != *LITELLM_MASTER_KEY* ]] || fail "the replay auto-approves, or the master key reached the line: $line"
  # reap's record of the session, kept apart from the item (a move to queued/ drops its session:).
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/replay/t-one@game-agent-1")" "$(printf '%s\t%s\t' "$(qfield "$(qitem running t-one)" session | cut -d: -f1)" game-agent-1)"
  # The pane line as a shell runs it: run, tail, mark, replay with a cleared env that names its result.
  pane="$SANDBOX/pane" && mkdir -p "$pane"
  printf '#!/usr/bin/env bash\necho "timeout $1" >> %q\n' "$pane/log" > "$pane/timeout"
  printf '#!/usr/bin/env bash\n[ "$1" != run-oomed ] || exit 1\necho "fleet-dispatch $*" >> %q; [ "$1" != run-result ] || echo "patch written, 1 file, +2 -1"\n' "$pane/log" > "$pane/fleet-dispatch"
  tmux_script "$(printf 'echo "tmux $*" >> %q' "$pane/log")"
  printf '#!/usr/bin/env bash\necho "srt ${*: -1} pair=$AGENT_RUN_PAIR result=$AGENT_RUN_RESULT key=${LITELLM_MASTER_KEY:-none} leak=${PANE_SECRET:-none}" >> %q\n' "$pane/log" > "$pane/srt"
  chmod +x "$pane"/*
  [ -e "$run/srt-$sid.json" ] || fail "no srt settings before the pane runs"
  TMUX_PANE=%7 PANE_SECRET=x PATH="$pane:$PATH" bash -c "${line#* :: }"
  assert_equal "$(cat "$pane/log")" "$(printf '%s\n' 'timeout 180m' 'fleet-dispatch trainee-review t-one' 'tmux set-option -t %7 @headless t-one' \
    'fleet-dispatch run-result t-one' "srt $sid pair=paid:glm result=patch written, 1 file, +2 -1 key=none leak=none")"
  [ ! -e "$run/srt-$sid.json" ] || fail "the srt settings outlived the pane"
  # A pane closed under the replay still removes the settings: tmux-close (reap's or a hand close) hangs up
  # only the pane's shell, the session leader, and not the viewer it waits on; a TERM does the same (ar-9572).
  for sig in HUP TERM; do
    echo '{}' > "$run/srt-$sid.json"
    printf '#!/usr/bin/env bash\nkill -%s $(ps -o sid= -p $$)\nexec sleep 120\n' "$sig" > "$pane/srt"
    run timeout 60 setsid -w env PATH="$pane:$PATH" bash -c "${line#* :: }"
    assert_equal "$status" 129
    [ ! -e "$run/srt-$sid.json" ] || fail "a pane closed by $sig left its srt settings"
  done
}

# ar-10061: harness_prep writes the srt settings before wt new, and only the pane's trap removed them, so a start whose
# wt new failed left one behind for each try.
@test "a sandboxed start whose wt new fails after its launch was built leaves no srt settings, and the item stays queued (ar-10061)" {
  trainee_start_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm
  assert_failure
  assert_output --partial 'wt new failed for queue item t-one; it stays queued'
  [ -n "$(qitem queued t-one)" ] || fail "the failed start moved the item: $output"
  # The launch was built past harness_prep, so its settings were written, and wt new was handed it.
  line=$(grep -m1 'opencode run' "$NOTES_FIXTURE/calls.log") || fail "wt new was not reached: $output"
  sid=$(sed -E 's/.*opencode run --standalone --auto --session (ses_eval[0-9]+) .*/\1/' <<<"$line")
  [[ "$sid" == ses_eval* ]] || fail "no session id on the run: $line"
  [[ "$line" == *"srt --settings $(printf %q "$SANDBOX/oc-public/run")/srt-$sid.json --"* ]] || fail "the launch names no srt settings: $line"
  [ -d "$SANDBOX/oc-public/run/tmp" ] || fail "harness_prep did not run"
  run ls "$SANDBOX/oc-public/run"; refute_output --partial "srt-"
  # A wt new cut off by its deadline (124) may still open the pane, so its settings stay for the pane's trap.
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; exit 124'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-one --harness paid --model glm
  assert_failure
  run ls "$SANDBOX/oc-public/run"; assert_output --partial "srt-ses_eval"
}

@test "run-result: a patch by files and lines, else the item's PR, its note, or its state" {
  trainee_start_ready
  TRAINEE_DIR_T="$HOME/.local/state/agentctl/dispatch/trainee" && mkdir -p "$TRAINEE_DIR_T"
  printf '%s\n' 'diff --git a/x.sh b/x.sh' '--- a/x.sh' '+++ b/x.sh' '@@ -1 +1,2 @@' '-a' '+b' '+c' \
    'diff --git a/y.md b/y.md' '--- a/y.md' '+++ b/y.md' '@@ -1,2 +1,2 @@' '-d' '--- sql' '+e' '+++ x' > "$TRAINEE_DIR_T/t-one.patch"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run-result t-one
  assert_success
  # A body line that reads like a header ("-- sql" removed, "++ x" added) still counts.
  assert_output 'patch written, 2 files, +4 -3'
  rm "$TRAINEE_DIR_T/t-one.patch"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run-result t-one
  assert_output 'queued'
  agent-queue set t-one note="session ended: no diff; requeued on claude" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run-result t-one
  assert_output 'session ended: no diff; requeued on claude'
  agent-queue set t-one pr=o/game#12 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run-result t-one
  assert_output 'PR o/game#12, queued'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run-result 'no/such'
  assert_failure 2
}

@test "trainee-review: the diff is a patch beside its base that waits for a batch review, the worktree is put back; no diff, and trainee-reject, send the row back on claude" {
  trainee_start_ready
  agent-queue add --project game --slug t-empty --priority high --tags tier1 "Fix the save title #pts/1" >/dev/null
  for s in t-one t-empty; do agent-queue set "$s" agent=paid model=glm trainee=paid:glm >/dev/null; agent-queue move "$s" running >/dev/null; done
  # The run's worktree is a linked one: in the main checkout the review refuses, since its reset would discard work there.
  m="$SANDBOX/main" && git init -q "$m" && printf 'a\n' > "$m/menu.md"
  git -C "$m" add menu.md && git -C "$m" -c user.name=t -c user.email=t@t commit -qm base
  printf 'mine\n' > "$m/menu.md"
  run bash -c "cd $(printf %q "$m") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-one"
  assert_failure 1; assert_output --partial 'is no linked worktree'
  assert_equal "$(cat "$m/menu.md")" mine
  git -C "$m" checkout -q -- menu.md
  w="$SANDBOX/wt" && git -C "$m" worktree add -q "$w" 2>/dev/null
  base=$(git -C "$w" rev-parse HEAD)
  # No diff: a reject, the row back in the queue on claude, its trainee kept so no trainee takes it again.
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-empty"
  assert_success
  assert_output --partial 'trainee-reject: t-empty is back in the queue, on claude: paid:glm stopped with no diff and no .no-diff marker (session end: not found)'
  f=$(qitem queued t-empty)
  [ -n "$f" ] || fail "the row with no diff did not go back to the queue"
  assert_equal "$(qfield "$f" agent)" claude
  assert_equal "$(qfield "$f" trainee)" paid:glm
  [ -z "$(agent-queue show review-t-empty --json 2>/dev/null)" ] || fail "a review item for no diff"
  run trainee_why "$(agent-queue show t-empty --json)"
  assert_failure; assert_output 'a ladder run took it once already (paid:glm)'
  # A diff touching a file the sandbox could not build is a reject too, named by the file, and the
  # worktree goes back to its base (ar-4739: the row's words no longer have to name its files).
  agent-queue add --project game --slug t-py --priority high --tags tier1 "Fix the save tool #pts/1" >/dev/null
  agent-queue set t-py agent=paid model=glm trainee=paid:glm >/dev/null; agent-queue move t-py running >/dev/null
  printf 'print(1)\n' > "$w/tool.py"
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-py"
  assert_success
  assert_output --partial 'trainee-reject: t-py is back in the queue, on claude: its diff touches tool.py, which is no markdown file'
  [ -n "$(qitem queued t-py)" ] || fail "the row whose diff touched tool.py did not go back to the queue"
  [ ! -e "$HOME/.local/state/agentctl/dispatch/trainee/t-py.patch" ] || fail "the rejected diff's patch is still there"
  assert_equal "$(git -C "$w" status --porcelain)" ''
  # A row that cannot move to review stays running, the diff in the worktree as well as the patch.
  printf 'b\n' > "$w/menu.md"; printf 'new\n' > "$w/title.md"
  # The verb moves the row in process: a file where the queue's review directory goes is what refuses it.
  [ ! -d "$AGENT_QUEUE_DIR/review" ] || rmdir "$AGENT_QUEUE_DIR/review"
  : > "$AGENT_QUEUE_DIR/review"
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-one"
  rm "$AGENT_QUEUE_DIR/review"
  assert_failure 1; assert_output --partial 'could not move t-one to review; it stays running'
  assert_equal "$(cat "$w/menu.md")" b
  assert_equal "$(jq -r .state <<<"$(agent-queue show t-one --json)")" running
  # A diff, an edit and a new file: saved as a patch beside its base, the worktree put back, and no
  # review item of its own: the row waits in review for the next batch review.
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-one"
  assert_success
  patch="$HOME/.local/state/agentctl/dispatch/trainee/t-one.patch"
  assert_output --partial "trainee-review: t-one's diff is $patch; it waits for the next batch review"
  grep -q '^+++ b/title.md' "$patch" || fail "the new file is not in the patch: $(cat "$patch")"
  assert_equal "$(cat "${patch%.patch}.base")" "$base"
  assert_equal "$(git -C "$w" status --porcelain)" ''
  assert_equal "$(git -C "$w" rev-parse HEAD)" "$base"
  git -C "$w" apply --check "$patch" || fail "the patch does not apply on its base"
  [ -z "$(agent-queue show review-t-one --json 2>/dev/null)" ] || fail "a per-diff review item was queued"
  it=$(agent-queue show t-one --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  assert_equal "$(jq -r .note <<<"$it")" 'trainee paid:glm left a diff; the next trainee batch review lands it or sends the row back'
  run trainee_waiting
  assert_equal "$(jq -r .slug <<<"$output")" t-one
  # The batch brief: the patch, its base and both verbs, for each waiting row.
  run trainee_batch_task trainee-batch-x "$(trainee_waiting)"
  assert_output --partial 'This is agent-queue item trainee-batch-x.'
  assert_output --partial '## Queue item t-one'
  assert_output --partial "on base $base of"
  assert_output --partial "git apply --3way $patch"
  assert_output --partial "fleet-dispatch trainee-reject t-one --why"
  assert_output --partial "agent-land <N> --item t-one"
  assert_output --partial "agent-queue set t-one review_fix=none"
  assert_output --partial "review_fix=small"
  # The review rejects it: the row goes back on claude and the patch goes.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one
  assert_failure 2
  # Its why goes on the trainee's model-lane run, where score prints it per pair.
  agent-queue set t-one lane_run=run-7 >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one --why "edits the wrong menu"
  assert_success
  grep -qx 'model-lane outcome run-7 redo --why edits the wrong menu --cause reject' "$NOTES_FIXTURE/calls.log" || fail "the reject filed no why on the run: $(cat "$NOTES_FIXTURE/calls.log" 2>/dev/null)"
  grep -qx 'model-lane outcome run-7 redo --cause reject' "$NOTES_FIXTURE/calls.log" || fail "the reject's requeue filed no reject cause"
  it=$(agent-queue show t-one --json)
  assert_equal "$(jq -r .state <<<"$it")" queued
  assert_equal "$(jq -r .note <<<"$it")" 'trainee paid:glm rejected: edits the wrong menu'
  assert_equal "$(jq -r .agent <<<"$it")" claude
  [ ! -e "$patch" ] && [ ! -e "${patch%.patch}.base" ] || fail "the rejected patch or its base is still there"
  run trainee_waiting
  assert_output ''
  # A row no trainee ran is refused by both verbs.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject fix-menu --why x
  assert_failure 2; assert_output --partial 'trainee-reject: no trainee ran fix-menu'
  # A row that is not running (here, the rejected one, back in the queue) is no run's tail.
  run bash -c "cd $(printf %q "$w") && $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") trainee-review t-one"
  assert_failure 2; assert_output --partial 'trainee-review: t-one is queued, not running'
}

@test "trainee-reject: a lane_run model-lane has no row for is logged again under its id, so the redo is filed on a run it knows (ar-10328)" {
  trainee_start_ready
  agent-queue set t-one agent=paid model=glm trainee=paid:glm type=fix size=s lane_run=run-lost >/dev/null
  agent-queue move t-one running >/dev/null
  # model-lane knows no run until a log call gives it one, as a row lost from runs.jsonl reads.
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in log) : > "$NOTES_FIXTURE/logged" ;; outcome) [ -e "$NOTES_FIXTURE/logged" ] || { echo "model-lane: no run $2" >&2; exit 1; } ;; esac'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one --why "edits the wrong menu"
  assert_success
  grep -q '^model-lane log --id run-lost --item t-one --task Fix the menu title .*--lane trainee --by rule --picked glm --ran glm --harness paid --class fix/s$' "$NOTES_FIXTURE/calls.log" || fail "the lost run was not logged again: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qx 'model-lane outcome run-lost redo --why edits the wrong menu --cause reject' "$NOTES_FIXTURE/calls.log" || fail "the reject's why was not filed on the re-logged run: $(cat "$NOTES_FIXTURE/calls.log")"
  assert_equal "$(grep -c '^model-lane log ' "$NOTES_FIXTURE/calls.log")" 1
  # The requeue's own outcome (agent-queue move) finds the row now, so nothing is left failing.
  grep -qx 'model-lane outcome run-lost redo --cause reject' "$NOTES_FIXTURE/calls.log" || fail "the requeue filed no redo"
  assert_equal "$(jq -r .state <<<"$(agent-queue show t-one --json)")" queued
  # An error that is not "no run" is no lost row: nothing is logged again.
  agent-queue add --project game --slug t-two --priority high --tags tier1 "Fix the menu footer #pts/1" >/dev/null
  agent-queue set t-two agent=paid model=glm trainee=paid:glm lane_run=run-busy >/dev/null
  agent-queue move t-two running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != outcome ] || { echo "model-lane: log busy" >&2; exit 1; }'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-two --why x
  assert_success
  ! grep -q '^model-lane log ' "$NOTES_FIXTURE/calls.log" || fail "a failure that is no lost row logged a run: $(cat "$NOTES_FIXTURE/calls.log")"
}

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
  # A provider end stamps when the ladder run ended, which outlives the end_reason the next start clears (ar-11966); a timeout stamps nothing.
  [ -n "$(agent-queue show t-prov --json | jq -r '.ladder_provider_end // empty')" ] || fail "a provider end left no ladder_provider_end stamp"
  assert_equal "$(agent-queue show t-time --json | jq -r '.ladder_provider_end // ""')" ''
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

# canary_scores <run>:<pass>... -- the bench store holds one score for each run
canary_scores() {
  local s
  mkdir -p "$HOME/.agent/bench"
  for s in "$@"; do
    jq -nc --arg r "${s%:*}" --argjson p "${s##*:}" '{run: $r, id: $r, pass: $p, rc: 0, epoch: 1793732700}'
  done > "$HOME/.agent/bench/canary.jsonl"
}

@test "canary-close: an item closes by the oracle verdict (fail is failed, pass ok); a run that ended outside the model (provider, timeout) is queued again unrated, once" {
  trainee_start_ready
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  # The bench store's scores: c-ok passed, c-bad failed, c-nr did not run, and the rest have none.
  canary_scores c-ok:true c-bad:false c-nr:null c-time:null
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
  # A failed verdict says why on the item (ar-9031); a pass has nothing to say.
  [[ "$(agent-queue show c-bad --json | jq -r '.note // ""')" == "fleet-bench canary verdict c-bad reported fail"* ]] || fail "a failed canary recorded no reason"
  assert_equal "$(agent-queue show c-ok --json | jq -r '.note // ""')" ''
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
  # A failed start has no run to score, so no verdict is read: the store's says fail, and these close cancelled.
  canary_scores c-dirty:false c-quiet:false c-ran:true
  FD="$REPO_ROOT/.local/bin/fleet-dispatch"
  for slug in c-dirty c-quiet; do
    agent-queue add --project game --slug "$slug" --from canary --priority high --tags tier1 "Canary $slug #pts/1" >/dev/null
    agent-queue set "$slug" "lane_run=run-$slug" >/dev/null; agent-queue move "$slug" running >/dev/null
  done
  run "$FD" canary-close c-dirty --no-start $'canary: c-7: the tree has uncommitted changes\n M scripts/x.sh'
  assert_success
  assert_equal "$(agent-queue show c-dirty --json | jq -r '[.state, .status, .cancel_why] | join("|")')" 'done|cancelled|canary start failed: canary: c-7: the tree has uncommitted changes M scripts/x.sh'
  grep -qx 'model-lane outcome run-c-dirty unrated --cause cancel' "$NOTES_FIXTURE/calls.log" || fail "a failed start filed no unrated run: $(cat "$NOTES_FIXTURE/calls.log")"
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
  canary_scores c-prov:true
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
  [[ "$line" == *" srt --settings "*" </dev/null; rc=\$?; { [ \$rc != 0 ] && fleet-dispatch run-oomed d-one @"*"; } || { fleet-dispatch direct-land d-one --rc \$rc; }; tmux set-option -t \"\$TMUX_PANE\" @headless d-one 2>/dev/null; "* ]] || fail "no direct landing after the sandboxed run: $line"
  [[ "$line" != *"trainee-review"* ]] || fail "a direct run hands off to review: $line"
  assert_called 'model-lane log --item d-one --task Fix the menu border #pts/3 --lane trainee --by rule --picked glm --ran glm --harness paid --class fix/s'
}

@test "direct-land: the diff is committed, pushed, opened as a PR and landed by agent-land; a failed run, no diff, a hook or CI path, or a failed landing sends the row back on claude, and a merged one stays" {
  trainee_start_ready
  local n=9  # one row an item: two at work on one row are refused (ar-11242); d-one's is ar-9
  for s in d-one d-empty d-rc d-hook d-held d-fail d-merged d-crit; do
    agent-queue add --project game --slug "$s" --priority high --tags tier1 "Fix the menu for $s #pts/3" >/dev/null
    agent-queue set "$s" agent=paid model=glm direct=paid:glm "row=game:ar-$n" >/dev/null; agent-queue move "$s" running >/dev/null; n=$((n + 1))
  done
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  git init -q --bare "$SANDBOX/origin.git"
  m="$SANDBOX/main" && git init -q -b main "$m" && printf 'a\n' > "$m/menu.txt"
  git -C "$m" add menu.txt && git -C "$m" commit -qm base && git -C "$m" remote add origin "$SANDBOX/origin.git" && git -C "$m" push -q origin main
  w="$SANDBOX/wt" && git -C "$m" worktree add -q -b game-d "$w" 2>/dev/null
  base=$(git -C "$w" rev-parse HEAD)
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ "$1 $2" != "pr create" ] || echo https://github.com/o/game/pull/77; [ "$1 $2" != "pr view" ] || echo "${PR_STATE:-OPEN}"'
  stub agent-land 'echo "agent-land $*" >> "$NOTES_FIXTURE/calls.log"; exit ${LAND_RC:-0}'
  export AGENT_LAND_ENTRY="$SANDBOX/bin/agent-land"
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
  # A protected file waits on the human, whom no direct run can wait for (its PR was closed under the ask).
  mkdir -p "$w/.claude/hooks" && printf 'x\n' > "$w/.claude/hooks/release-guard.py"
  land d-held
  assert_success; assert_output --partial 'd-held is back in the queue, on claude: its diff changes a protected file (.claude/hooks/release-guard.py)'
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
