#!/usr/bin/env bats
# fleet-sessions state (lib/state.sh): the state document, tick, --write, the metrics file, labels, explain, ETA and board cells,
# and the ledger that keeps every nudge to once per fact.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 70 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "the ledger nudges once per fact, and a new fact is nudgeable again" {
  run nudged sid-1 'STALLED PR #9 CI red @feat/x'
  assert_failure
  mark sid-1 'STALLED PR #9 CI red @feat/x'
  run nudged sid-1 'STALLED PR #9 CI red @feat/x'
  assert_success
  run nudged sid-1 'LANDED PR #9 merged, tree clean @feat/x'
  assert_failure
}

@test "three passes marking a DONE fact whose tail shrank send one nudge, and the escalation survives (2026-11-07)" {
  # dotfiles-agent-6 was told to wind down by three passes: its queued phases started between them
  mark sid-3 'DONE clean, nothing on the branch, plan finished, its next phases are queue items: p3 p4 p5'
  escalate sid-3 'DONE clean, nothing on the branch, plan finished, its next phases are queue items: p3 p4 p5'
  run mark sid-3 'DONE clean, nothing on the branch, plan finished, its next phases are queue items: p4 p5'
  assert_failure 1
  assert_output --partial 'already nudged for this fact'
  run mark sid-3 'DONE clean, nothing on the branch, its PRs #658,#1479 merged, no plan file, its PR landed'
  assert_failure 1
  run nudged sid-3 'DONE clean, no plan file'
  assert_success
  run escalated sid-3 'DONE clean, no plan file'
  assert_success
  # another bucket is a new fact: it is nudged, and clears the escalation
  mark sid-3 'LANDED PR #9 merged, tree clean @feat/x'
  run escalated sid-3 'LANDED PR #9 merged, tree clean @feat/x'
  assert_failure
  # a LANDED fact is one fact too: its queued tail shrinks as the items start (ar-1576)
  run mark sid-3 'LANDED PR #9 merged, next phase: queued:p4'
  assert_failure 1
  # a STALLED fact stays exact
  mark sid-3 'STALLED PR #9 CI red @feat/x'
  run mark sid-3 'STALLED PR #9 CI red @feat/y'
  assert_success
}

@test "a session that left DONE keeps its entry, and its close claim is one per session for good (ar-1863)" {
  mark sid-4 'DONE clean, no plan file'
  mark --close sid-5
  mark sid-6 'STALLED PR #9 CI red @feat/x'
  release_left "$(printf 'DONE\tt1\tsid-4\nWORKING\tt2\tsid-5\nWORKING\tt3\tsid-6\n')"
  run nudged sid-4 'DONE clean, no plan file'
  assert_success
  # sid-5 left DONE, and its claim stays: a second close is refused
  run mark --close sid-5
  assert_failure 1
  assert_output --partial 'already sent its close nudge'
  run mark --close ../x
  assert_failure 2
  # a STALLED fact is not a close and is marked as before
  run nudged sid-6 'STALLED PR #9 CI red @feat/x'
  assert_success
  run mark sid-6 'STALLED PR #9 green, not merged @feat/x'
  assert_success
}

@test "the close claim and the fact ledger never block each other (ar-1848, 2026-11-18)" {
  # 2026-11-18: a LANDED message held unseen in a manual-mode session marked its fact, and the close keyed on that mark was never typed
  mark sid-8 'LANDED PR #1903 merged, tree clean @agent-15-stop-upstream-deletes'
  escalate sid-8 'LANDED PR #1903 merged, tree clean @agent-15-stop-upstream-deletes'
  run mark --close sid-8
  assert_success
  # the claim left the fact and its escalation alone
  run nudged sid-8 'LANDED PR #1903 merged, tree clean @agent-15-stop-upstream-deletes'
  assert_success
  run escalated sid-8 'LANDED PR #1903 merged, tree clean @agent-15-stop-upstream-deletes'
  assert_success
  # 2026-11-12: a mark of another fact replaced the single ledger slot; the claim is apart from it
  mark sid-8 'STALLED PR #1904 CI red @agent-15-stop-upstream-deletes@0123456789ab'
  run mark --close sid-8
  assert_failure 1
  assert_output --partial 'already sent its close nudge'
}

@test "each claim mark takes is appended to nudges.jsonl, keyed by session, and a refused one is not (ar-461)" {
  mkdir -p "$(dirname "$STATE_FILE")"
  jq -n '{sessions: [{session_id: "sid-1", target: "lab/dotfiles-agent-3:1", project: "dotfiles", bucket: "STALLED"}]}' > "$STATE_FILE"
  mark sid-1 'STALLED PR #9 CI red @feat/x'
  run mark sid-1 'STALLED PR #9 CI red @feat/x'
  assert_failure 1
  mark sid-1 'LANDED PR #9 merged, tree clean @feat/x'
  mark --close sid-1
  run mark --close sid-1
  assert_failure 1
  # a close nothing was typed into is given back, and logged as such; the next claim is a new line
  mark --release sid-1
  mark --release sid-1
  mark --close sid-1
  # a row the document no longer lists is still logged, with no row fields
  mark sid-gone 'DONE clean, no plan file'
  run jq -sc 'map([.sid, .kind, .fact, .target, .project, .bucket])' "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  assert_output '[["sid-1","nudge","STALLED PR #9 CI red @feat/x","lab/dotfiles-agent-3:1","dotfiles","STALLED"],["sid-1","nudge","LANDED PR #9 merged, tree clean @feat/x","lab/dotfiles-agent-3:1","dotfiles","STALLED"],["sid-1","close",null,"lab/dotfiles-agent-3:1","dotfiles","STALLED"],["sid-1","close-released",null,"lab/dotfiles-agent-3:1","dotfiles","STALLED"],["sid-1","close",null,"lab/dotfiles-agent-3:1","dotfiles","STALLED"],["sid-gone","nudge","DONE clean, no plan file",null,null,null]]'
  run jq -se 'all(.at | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}([+-][0-9]{2}:[0-9]{2}|Z)$"))' "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  assert_success
  # an unreadable document is not a lost nudge
  rm -f "$STATE_FILE"
  mark sid-2 'STALLED PR #10 CI red @feat/y'
  echo '{not json' > "$STATE_FILE"
  mark sid-3 'STALLED PR #11 CI red @feat/z'
  run jq -c 'select(.sid == "sid-2" or .sid == "sid-3") | [.kind, .target]' "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  assert_output $'["nudge",null]\n["nudge",null]'
  # a log it cannot append to is reported, and the claim still stands
  rm -f "$FLEET_SHEPHERD_DIR/nudges.jsonl"; mkdir "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  run mark sid-4 'STALLED PR #12 CI red @feat/w'
  assert_success
  assert_output --partial 'could not append the nudge for sid-4'
  run nudged sid-4 'STALLED PR #12 CI red @feat/w'
  assert_success
  # a release refused for a bad id, like the claim
  run mark --release ../x
  assert_failure 2
}

@test "a NEEDS fact is one key across branch and head, and leaving NEEDS releases its escalation (ar-233)" {
  # an escalation written in the old shape, with the branch and head, still matches
  escalate sid-7 'NEEDS 1 pending ask(s) @feat/x@0123456789ab'
  run escalated sid-7 'NEEDS 1 pending ask(s)'
  assert_success
  run escalated sid-7 'NEEDS 1 pending ask(s) @feat/y'
  assert_success
  run escalated sid-7 'NEEDS waiting on a prompt or permission'
  assert_failure
  # still NEEDS: kept; left NEEDS: released, and the nudged fact beside it is kept
  mark sid-8 'STALLED PR #9 CI red @feat/x'
  escalate sid-8 'NEEDS 1 pending ask(s)'
  release_left "$(printf 'NEEDS\tt1\tsid-7\nWORKING\tt2\tsid-8\n')"
  run escalated sid-7 'NEEDS 1 pending ask(s)'
  assert_success
  run escalated sid-8 'NEEDS 1 pending ask(s)'
  assert_failure
  run nudged sid-8 'STALLED PR #9 CI red @feat/x'
  assert_success
}

@test "escalate pages once per fact, keeps the nudge, and a new nudge clears it" {
  mark sid-2 'STALLED PR #9 CI red @feat/x'
  run escalated sid-2 'STALLED PR #9 CI red @feat/x'
  assert_failure
  escalate sid-2 'STALLED PR #9 CI red @feat/x'
  run escalated sid-2 'STALLED PR #9 CI red @feat/x'
  assert_success
  run nudged sid-2 'STALLED PR #9 CI red @feat/x'
  assert_success
  mark sid-2 'STALLED PR #9 green, not merged @feat/x'
  run escalated sid-2 'STALLED PR #9 CI red @feat/x'
  assert_failure
}

@test "an overdue nudge to a NEEDS session keeps its NEEDS escalation, so the ask pages once (ar-229)" {
  escalate sid-10 'NEEDS 1 pending ask(s)'
  mark sid-10 'overdue Phase 2: rollout'
  run nudged sid-10 'overdue Phase 2: rollout'
  assert_success
  run escalated sid-10 'NEEDS 1 pending ask(s)'
  assert_success
  # still NEEDS: kept; left NEEDS: released, and the overdue nudge beside it is kept
  release_left "$(printf 'NEEDS\tt1\tsid-10\n')"
  run escalated sid-10 'NEEDS 1 pending ask(s)'
  assert_success
  release_left "$(printf 'WORKING\tt1\tsid-10\n')"
  run escalated sid-10 'NEEDS 1 pending ask(s)'
  assert_failure
  run nudged sid-10 'overdue Phase 2: rollout'
  assert_success
  # a NEEDS nudge (fleet-shepherd needs_nudge) keeps the escalation; leaving NEEDS drops only the escalation (bd-35)
  escalate sid-11 'NEEDS 1 pending ask(s)'
  mark sid-11 'NEEDS 1 pending ask(s) @feat/y'
  run escalated sid-11 'NEEDS 1 pending ask(s)'
  assert_success
  release_left "$(printf 'WORKING\tt1\tsid-11\n')"
  run nudged sid-11 'NEEDS 1 pending ask(s)'
  assert_success
  run escalated sid-11 'NEEDS 1 pending ask(s)'
  assert_failure
  # any other escalation is cleared by a new nudge, so a fact that comes back pages again
  mark sid-10 'STALLED PR #9 CI red @feat/x'
  escalate sid-10 'STALLED PR #9 CI red @feat/x'
  mark sid-10 'STALLED PR #9 green, not merged @feat/x'
  run escalated sid-10 'STALLED PR #9 CI red @feat/x'
  assert_failure
}

@test "escalating a finding to the human records a page on its episode; a session or shepherd-class one does not" {
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/bench.calls"\n' "$SANDBOX" > "$SANDBOX/bin/fleet-bench"
  chmod +x "$SANDBOX/bin/fleet-bench"
  escalate finding-starved-pool-other 'starved pool:other @1700000000 human'
  escalate finding-starved-pool-other 'starved pool:other @1700000000 shepherd'
  escalate sid-2 'STALLED PR #9 CI red @feat/x human'
  run cat "$SANDBOX/bench.calls"
  assert_output 'respond starved pool:other @1700000000 shepherd paged'
}

@test "mark refuses a session id that would escape the ledger" {
  run mark ../evil 'x'
  assert_failure 2
  [ ! -e "$HOME/.agent/evil" ]
}

@test "end to end: a row carries agent-panel's context window, and null when it knows none" {
  landed_fixture
  PANEL_WINDOW=200000 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r '"\(.context_tokens) \(.context_window)"' <<<"$output")" = "5 200000" ]
  # Negative control: an unknown window stays null, never 0, so no reader draws an empty meter.
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r '"\(.context_tokens) \(.context_window)"' <<<"$output")" = "5 null" ]
}

@test "end to end: a row carries the model id running, and null before the first turn" {
  landed_fixture
  PANEL_MODEL=claude-sonnet-5-5 PANEL_HARNESS=claude panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r '"\(.model) \(.harness)"' <<<"$output")" = "claude-sonnet-5-5 claude" ]
  # Another harness model id passes through too.
  PANEL_MODEL=gpt-5.1-codex PANEL_HARNESS=codex panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r '"\(.model) \(.harness)"' <<<"$output")" = "gpt-5.1-codex codex" ]
  # Negative control: no transcript turn yet is null, never a guessed model.
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .model <<<"$output")" = null ]
}

@test "end to end: a row carries the open job its shell waits on, and null when none is known" {
  # fleet-dispatch counts no open_job queue session toward its pace target (pipeline-eval-p2).
  landed_fixture
  PANEL_STATUS=shell PANEL_JOB=queue panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .open_job <<<"$output")" = "queue" ]
  # Negative control: no open job known reads null, never the "-" placeholder.
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .open_job <<<"$output")" = "null" ]
}

@test "end to end: a row carries attached from agent-panel, and no close step reads it" {
  # session-close-overdue skips a row on screen: close_sample never closes it (ar-4271).
  landed_fixture
  PANEL_ATTACHED=true panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .attached <<<"$output")" = true ]
  local shown="$(jq -c .close <<<"$output")"
  # Negative control: off screen reads false, with the same close verdict.
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .attached <<<"$output")" = false ]
  [ "$(jq -c .close <<<"$output")" = "$shown" ]
}

@test "end to end: a row carries in_manual_mode from agent-panel's manual_mode (ar-4046)" {
  landed_fixture
  PANEL_MANUAL=true panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .in_manual_mode <<<"$output")" = true ]
  # Negative control: the default (non-manual) mode reads false.
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .in_manual_mode <<<"$output")" = false ]
}

@test "end to end: a pane fleet-dispatch restore reopened adds the quiet it had before the reboot to its age, never the outage (ar-4141)" {
  landed_fixture
  # A claude started 10 minutes ago on a conversation quiet two hours: the bare age holds it.
  PANEL_AGE_S=600 PANEL_IDLE_S=7200 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  rm -f "$NOTES_FIXTURE/tmux.panes"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .quiet_before_min <<<"$output")" = null ]
  [ "$(jq -r .close.why <<<"$output")" = "quiet 10m of 60m" ]
  # Its pane carries @fleet_restored: the server was last seen 30 minutes ago, after 90 quiet minutes.
  printf '%s\n' "%7 $(( $(date +%s) - 1800 ))" > "$NOTES_FIXTURE/tmux.panes.lab"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .quiet_before_min <<<"$output")" = 90 ]
  [ "$(jq -r '"\(.close.verdict): \(.close.why)"' <<<"$output")" = "now: quiet 100m, nothing to land" ]
  assert_called "tmux -L lab list-panes -a -f #{@fleet_restored} -F #{pane_id} #{@fleet_restored}"
  # Active 5 minutes before the server died 100 minutes ago: the outage is not quiet, 5 + 10 is.
  printf '%s\n' "%7 $(( $(date +%s) - 6900 ))" > "$NOTES_FIXTURE/tmux.panes.lab"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .close.why <<<"$output")" = "quiet 15m of 60m" ]
}

@test "end to end: a row with an empty field keeps every later field in its slot (ar-1500)" {
  # 2026-11-10 fleet-bench: jq "string (\"-\") cannot be parsed as a number". read collapses an empty
  # tab field, so a park ledger with no cwd shifted plan_file's "-" into context_tokens and
  # json_rows died, taking every row of that pass with it.
  landed_fixture
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=s2 server=lab target=lab/s2:3 pane=%9 direct=0 pid=1 session_id=sid-2 \
    cwd= from= status=shell why=park "parked=$(( $(date +%s) - 1800 ))" 'resume=claude --resume sid-2' \
    > "$HOME/.agent/parked/s2"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = PARKED ]
  [ "$(jq -r .session_id <<<"$output")" = sid-2 ]
  [ "$(jq -r .idle_min <<<"$output")" = 30 ]
  [ "$(jq -r .context_tokens <<<"$output")" = 0 ]
  # a live panel row whose numbers are empty strings and whose cwd is empty reads the same way
  rm "$HOME/.agent/parked/s2"
  printf '#!/usr/bin/env bash\necho %q\n' \
    '{"target":"lab/s3:1","pane":"lab/%4","status":"idle","plan_mode":false,"session_id":"sid-3","cwd":"","idle_since":"","context_tokens":"","plan_file":""}' \
    > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .session_id <<<"$output")" = sid-3 ]
  [ "$(jq -r .pane <<<"$output")" = %4 ]
  [ "$(jq -r .context_tokens <<<"$output")" = 0 ]
  [ "$(jq -r .plan_file <<<"$output")" = - ]
}

@test "label adds, removes and prints a session's labels, by target, tmux session or self" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 +manual
  assert_output manual
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying
  assert_output manual,quality:simplifying
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self -manual
  assert_output quality:simplifying
  # manual is the human's: a session cannot add it to itself, and is pointed at stay (ar-4124)
  CLAUDE_CODE_SESSION_ID=sid-9 run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label self +manual
  assert_failure 2
  [[ "$stderr" == *"takes +stay"* ]]
  CLAUDE_CODE_SESSION_ID=sid-9 run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label self ^manual
  assert_failure 2
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self +stay
  assert_output quality:simplifying,stay
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self -stay
  assert_output quality:simplifying
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c .labels <<<"$output")" = '["quality:simplifying"]' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" label lab/s1:1 -quality:simplifying
  [ "$output" = - ]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-9" ]
}

@test "label self in tmux is the live row in this pane, not CLAUDE_CODE_SESSION_ID (ar-4148)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  # the env id differs from the row's transcript id, as on hub/dotfiles:3 (2026-11-20)
  TMUX="$SANDBOX/tmux/lab,1,0" TMUX_PANE=%7 CLAUDE_CODE_SESSION_ID=sid-env \
    run "$REPO_ROOT/.local/bin/fleet-sessions" label self +stay
  assert_success
  assert_output stay
  [ -f "$FLEET_SHEPHERD_DIR/labels/sid-9" ]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-env" ]
  # a pane with no live row is refused, not filed under the env id
  TMUX="$SANDBOX/tmux/lab,1,0" TMUX_PANE=%99 CLAUDE_CODE_SESSION_ID=sid-env \
    run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label self +chat
  assert_failure 2
  [[ "$stderr" == *"no live session matches 'lab/%99'"* ]]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-env" ]
  # the same pane id on another server is not this session
  TMUX="$SANDBOX/tmux/hub,1,0" TMUX_PANE=%7 run "$REPO_ROOT/.local/bin/fleet-sessions" label self +chat
  assert_failure 2
  # a pane no row holds (a popup) falls back to the env id only when a live row carries it
  TMUX="$SANDBOX/tmux/lab,1,0" TMUX_PANE=%99 CLAUDE_CODE_SESSION_ID=sid-9 \
    run "$REPO_ROOT/.local/bin/fleet-sessions" label self +chat
  assert_output stay,chat
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 -chat >/dev/null
  # NEGATIVE CONTROL: outside tmux the env id is the only identity
  CLAUDE_CODE_SESSION_ID=sid-env run "$REPO_ROOT/.local/bin/fleet-sessions" label self +chat
  assert_output chat
  [ -f "$FLEET_SHEPHERD_DIR/labels/sid-env" ]
}

@test "tick prunes a label file unseen FLEET_LABEL_GRACE_H, and a row it reads keeps its file fresh (ar-4148)" {
  landed_fixture
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +manual >/dev/null
  mkdir -p "$FLEET_SHEPHERD_DIR/labels"
  echo manual > "$FLEET_SHEPHERD_DIR/labels/sid-gone"
  echo manual > "$FLEET_SHEPHERD_DIR/labels/sid-recent"
  touch -d '-2 days' "$FLEET_SHEPHERD_DIR/labels/sid-gone" "$FLEET_SHEPHERD_DIR/labels/sid-9"
  touch -d '-1 hour' "$FLEET_SHEPHERD_DIR/labels/sid-recent"
  # a failed agent-panel read keeps the last rows, so sid-9 is seen; sid-gone is past the grace
  cp "$SANDBOX/bin/agent-panel" "$SANDBOX/panel.ok"
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(cat "$FLEET_SHEPHERD_DIR/labels/sid-9")" = manual ]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-gone" ]
  [ -f "$FLEET_SHEPHERD_DIR/labels/sid-recent" ]
  # the tick touched sid-9, so an empty read that succeeds (a reboot before the restore) keeps it
  [ "$(stat -c %Y "$FLEET_SHEPHERD_DIR/labels/sid-9")" -gt $(( $(date +%s) - 600 )) ]
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(cat "$FLEET_SHEPHERD_DIR/labels/sid-9")" = manual ]
  # NEGATIVE CONTROL: a zero grace prunes every file whose session has no row
  FLEET_LABEL_GRACE_H=0 run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-recent" ]
}

@test "label takes the short id the list views print: a unique prefix of 8 or more characters (2026-11-30)" {
  export PANEL_SID=a34ec339-5fff-41cc-85f6-9332e1e799e0
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" label a34ec339 +manual
  assert_success; assert_output manual
  [ -e "$FLEET_SHEPHERD_DIR/labels/$PANEL_SID" ]
  # Negative control: a prefix under 8 characters is no id.
  run "$REPO_ROOT/.local/bin/fleet-sessions" label a34ec33 +x
  assert_failure 2
}

@test "label names an id prefix that starts two live sessions as ambiguous" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  printf '%s\n' '#!/usr/bin/env bash' \
    "echo '{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"session_id\":\"a34ec339-1\"}'" \
    "echo '{\"target\":\"lab/s2:1\",\"pane\":\"lab/%8\",\"session_id\":\"a34ec339-2\"}'" > "$SANDBOX/bin/agent-panel"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label a34ec339 +manual
  assert_failure 2
  [[ "$stderr" == *"'a34ec339' starts 2 live session ids"* ]]
  run "$REPO_ROOT/.local/bin/fleet-sessions" label a34ec339-2 +manual
  assert_success; assert_output manual
}

@test "label refuses an unknown session and a malformed op" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" label nope +x
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1 manual
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1 '+../x'
  assert_failure 2
  [ ! -d "$FLEET_SHEPHERD_DIR/labels" ] || [ -z "$(ls -A "$FLEET_SHEPHERD_DIR/labels")" ]
}

@test "label lets a gone coordinator go: its full id takes -name, the file goes and the watch's label store reads clear (ar-10529)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  # ffc503dc on 2026-12-18: the coordinator left the fleet, its transcript gone, and paged until the 24h prune
  local gone=ffc503dc-59d3-42a8-8f0c-7d6b7e13482b
  mkdir -p "$FLEET_SHEPHERD_DIR/labels"
  printf 'coordinator\nstay\n' > "$FLEET_SHEPHERD_DIR/labels/$gone"
  # a gone session takes only removals: nothing labels a session that cannot run
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label "$gone" +manual
  assert_failure 2
  [[ "$stderr" == *"a gone session takes only -name, got '+manual'"* ]]
  [ "$(cat "$FLEET_SHEPHERD_DIR/labels/$gone")" = "$(printf 'coordinator\nstay')" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" label "$gone" -coordinator
  assert_success; assert_output stay
  run "$REPO_ROOT/.local/bin/fleet-sessions" label "$gone" -stay
  assert_success; [ "$output" = - ]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/$gone" ]
  # the coordinator-gone watch's half in the label store: no file holds coordinator
  ! grep -rlxF coordinator "$FLEET_SHEPHERD_DIR/labels"
  # NEGATIVE CONTROL: with no label file the id names nothing, and a short id never names a gone session
  run "$REPO_ROOT/.local/bin/fleet-sessions" label "$gone" -coordinator
  assert_failure 2
  echo coordinator > "$FLEET_SHEPHERD_DIR/labels/$gone"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label ffc503dc -coordinator
  assert_failure 2
  [ "$(cat "$FLEET_SHEPHERD_DIR/labels/$gone")" = coordinator ]
  # a dot file in the store is a replace's temp, never a session
  echo coordinator > "$FLEET_SHEPHERD_DIR/labels/.tmp-x"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label .tmp-x -coordinator
  assert_failure 2
  [ -f "$FLEET_SHEPHERD_DIR/labels/.tmp-x" ]
}

@test "label ^name flips a label, and a change lands on the session's tmux window" {
  landed_fixture
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  echo '{"sessions":[{"session_id":"sid-9","target":"lab/s1:1","bucket":"WORKING","labels":[]}]}' > "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 ^manual
  assert_output manual
  grep -qxF "tmux -L lab set-option -wq -t =s1:1 @fleet_labels manual" "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 ^manual
  [ "$output" = - ]
  grep -qxF "tmux -L lab set-option -wqu -t =s1:1 @fleet_labels" "$NOTES_FIXTURE/calls.log"
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-9" ]
}

@test "tmux_project sets stage and labels per server in one call and clears windows with no session" {
  local doc="$SANDBOX/state.json"
  jq -n '{sessions: [
    {session_id: "a", target: "lab/s1:1", bucket: "STALLED", labels: ["manual", "quality:x"]},
    {session_id: "b", target: "lab/s2:3", bucket: "WORKING", labels: []},
    {session_id: "c", target: "hub/dotfiles:2", bucket: "LANDED"},
    {session_id: "d", target: "no-server-here", bucket: "DONE"}]}' > "$doc"
  printf 's1:1\ngone:4\n' > "$NOTES_FIXTURE/tmux.fleet_windows.lab"
  : > "$NOTES_FIXTURE/calls.log"
  tmux_project "$doc"
  local lab hub
  lab="$(grep -F 'tmux -L lab set-option' "$NOTES_FIXTURE/calls.log")"
  hub="$(grep -F 'tmux -L hub set-option' "$NOTES_FIXTURE/calls.log")"
  [ "$(grep -c 'set-option' "$NOTES_FIXTURE/calls.log")" = 2 ]
  [ "$lab" = "tmux -L lab set-option -wq -t =s1:1 @fleet_stage STALLED ; set-option -wq -t =s1:1 @fleet_labels manual,quality:x ; set-option -wq -t =s2:3 @fleet_stage WORKING ; set-option -wqu -t =s2:3 @fleet_labels ; set-option -wqu -t =gone:4 @fleet_stage ; set-option -wqu -t =gone:4 @fleet_labels" ]
  [ "$hub" = "tmux -L hub set-option -wq -t =dotfiles:2 @fleet_stage LANDED ; set-option -wqu -t =dotfiles:2 @fleet_labels" ]
}

@test "transitions names what appeared, left, or changed a stage cell, and nothing else" {
  { cells a s-a pending WORKING; cells b s-b pass DONE; cells d s-d pass DONE one; } > "$SANDBOX/prev"
  # a: CI went red and the stage followed; b: only idle and age moved; c: new; d: its project moved
  { cells a s-a fail STALLED; cells b s-b pass DONE | sed 's/5m/9m/; s/1h0m/1h4m/'; cells c s-c - LANDED; cells d s-d pass DONE two; } > "$SANDBOX/cur"
  run transitions "$SANDBOX/prev" "$SANDBOX/cur"
  assert_line 's-a  ci pending -> fail, stage WORKING -> STALLED (why STALLED)'
  assert_line 's-c  new: LANDED (why LANDED) sid=c'
  assert_line 's-c  project - -> proj'
  assert_line 's-d  project one -> two'
  [ "${#lines[@]}" -eq 4 ]
  run transitions "$SANDBOX/cur" "$SANDBOX/prev"
  assert_line 's-c  gone sid=c'
}

@test "end to end: tick writes the state document and logs a change once, on the next tick" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  assert_output ''
  [ "$(jq -r '.sessions[0].bucket' "$doc")" = LANDED ]
  [ "$(jq -r '.sessions[0] | has("eta")' "$doc")" = false ]
  [ -s "$FLEET_SHEPHERD_DIR/watch.state" ]
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]

  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  run cat "$FLEET_SHEPHERD_DIR/watch.log"
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality - -> simplifying$'
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(wc -l < "$FLEET_SHEPHERD_DIR/watch.log")" -eq 1 ]
}

@test "tick with FLEET_SESSIONS_PROFILE ends on one journal line with its wall and CPU time and each stage's (ar-8456)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  assert_output ''
  [ "$(grep -c . <<<"$stderr")" -eq 1 ]
  local s
  for s in sources parked remote rows main_rows checkout_rows shared_rows collect eta write_state; do
    [[ "$stderr" =~ " $s "[0-9.]+/[0-9.]+ ]] || fail "no $s step in: $stderr"
  done
  [[ "$stderr" =~ ^"fleet-sessions: tick took "[0-9.]+"s wall "[0-9.]+"s cpu; " ]] || fail "$stderr"
  # Off, a tick prints nothing.
  unset FLEET_SESSIONS_PROFILE
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  assert_output ''
}

@test "a tick its unit's timeout stops still logs its line, as stopped, with the steps that finished (ar-8456)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  # The unit's timeout, played by agent-panel: once it has answered, it sends TERM to this test's tick, by the pid
  # the tick recorded as it started (exec keeps it), never by a name another test's tick shares.
  mv "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/agent-panel.real"
  printf '#!/usr/bin/env bash\n%q "$@"\nkill -TERM "$(cat %q)"\n' "$SANDBOX/bin/agent-panel.real" "$SANDBOX/tick.pid" > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  run --separate-stderr bash -c 'echo $$ > "$1"; exec "$2" tick' _ "$SANDBOX/tick.pid" "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 143
  [ "$(grep -c 'fleet-sessions: tick' <<<"$stderr")" -eq 1 ] || fail "$stderr"
  [[ "$stderr" =~ "fleet-sessions: tick was stopped after "[0-9.]+"s wall "[0-9.]+"s cpu; per step" ]] || fail "$stderr"
}

# The state document counts a session as live until a write drops it, so the wake an item's close writes can reach
# a kick that still sees it (ar-5046). seed_live <n>: the previous tick's document, n sessions live in it.
seed_live() {
  mkdir -p "$XDG_STATE_HOME/fleet"
  jq -cn --argjson n "$1" '{generated_epoch: 1, vocab: {finished: ["DONE", "LANDED"]},
    sessions: [range($n) | {target: "old/s:\(.)", bucket: "WORKING"}]}' > "$XDG_STATE_HOME/fleet/state.json"
}

@test "a state write wakes a fleet-dispatch kick when it lowers the live count, tick and --write alike, and only then (ar-5046)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  local wake="$FLEET_DISPATCH_DIR/.wake"
  landed_fixture   # one LANDED session: finished, so the document counts none live

  # no document before: nothing to compare, nothing to wake
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ ! -e "$wake" ] || fail "the first tick woke a kick: $(cat "$wake")"

  # the same count as the last tick: no wake
  seed_live 0
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ ! -e "$wake" ] || fail "an unchanged count woke a kick: $(cat "$wake")"

  # two live before, none now: the wake names the drop, and the document it points at already holds the new count
  seed_live 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ -s "$wake" ] || fail "a drop from 2 to 0 woke no kick"
  grep -qF 'fleet-sessions: live sessions 2 -> 0' "$wake"
  [ "$(fleet_live_count "$XDG_STATE_HOME/fleet/state.json")" = 0 ]

  # a hand --write that lowers the count wakes it too, so the next tick's baseline is not a swallowed drop
  rm -f "$wake"
  seed_live 3
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  grep -qF 'fleet-sessions: live sessions 3 -> 0' "$wake"

  # NEGATIVE CONTROLS: one STALLED session now. The same count is no event, and neither is a rise
  rm -f "$wake"
  panel "$SANDBOX/wt"; rm "$LEDGER_DIR/prs.tsv"   # clean_fixture past its landed_fixture, which this test ran already
  queue_item running lab:s1
  seed_live 1
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(fleet_live_count "$XDG_STATE_HOME/fleet/state.json")" = 1 ]
  [ ! -e "$wake" ] || fail "an equal nonzero count woke a kick: $(cat "$wake")"
  seed_live 0
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(fleet_live_count "$XDG_STATE_HOME/fleet/state.json")" = 1 ]
  [ ! -e "$wake" ] || fail "a rise in the live count woke a kick: $(cat "$wake")"
}

@test "q_row: a row reads the live items, its own and their validate items, in queue order, never the whole queue (ar-6918)" {
  # 2026-11-30 a week of items was 7.5 MB, and each of 60 rows passed it into ten jq calls: the tick took 275s.
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf '%s\n' \
    '{"slug":"old","state":"done"}' \
    '{"slug":"a","state":"done","validate":"validate-a-1"}' \
    '{"slug":"live","state":"running"}' \
    '{"slug":"validate-a-1","state":"done","verdict":"fail","verdict_head":"abc"}' \
    '{"slug":"a","state":"done","project":"other"}' \
    '{"slug":"b","state":"queued"}' > "$CACHE/qall"
  local qlive; local -a qline qvalid; local -A qidx
  q_index "$CACHE/qall"
  [ "$(q_row - | jq -r .slug | paste -sd' ')" = "live b" ]
  [ "$(q_row a | jq -r .slug | paste -sd' ')" = "a live validate-a-1 a b" ]
  # what each reader would pick in the whole queue, it picks in the slice
  [ "$(pr_wait 1 OPEN - - PASS 9 abc '' "$(q_row a)" a GREEN | tail -n1)" = "failed validate-a-1" ]
  [ "$(q_items a | jq -sc 'map(.project)')" = '[null,"other"]' ]
  # a validate slug with no item, an empty slug and an unknown one add nothing
  printf '%s\n' '{"slug":"c","state":"done","validate":"gone"}' > "$CACHE/qall"
  q_index "$CACHE/qall"
  [ "$(q_row ",c,zz" | jq -r .slug)" = c ]
}

@test "tick on a machine that does not hold the fleet lease leaves the shared ledger alone (ar-3439)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/holder.state"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  rm "$SANDBOX/lease-held"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [[ "$stderr" == *"tick skipped: this machine does not hold the fleet lease"* ]]
  cmp "$SANDBOX/holder.state" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]
  # NEGATIVE CONTROL: the holder's tick logs the same change.
  : > "$SANDBOX/lease-held"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  grep -q 'quality - -> simplifying' "$FLEET_SHEPHERD_DIR/watch.log"
}

@test "a tick whose lease lapses during its pass leaves the shared ledger alone (ar-3439)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/holder.state"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  # Held for the first read only (the entry check), lapsed by the write.
  printf '#!/usr/bin/env bash\n[ -e %q ] || exit 1\nrm %q\n' "$SANDBOX/lease-once" "$SANDBOX/lease-once" > "$SANDBOX/bin/fleet-lease"
  : > "$SANDBOX/lease-once"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [[ "$stderr" == *"tick skipped: the fleet lease moved during this pass"* ]]
  cmp "$SANDBOX/holder.state" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]
}

@test "SIGINT to fleet-sessions alone ends the pass at once, its children with it (nc-42)" {
  interrupt_pass INT
}

@test "SIGTERM to fleet-sessions alone leaves no orphan of the pass and no scratch dir (nc-42)" {
  interrupt_pass TERM
}

@test "eta_cells: today's finish as HH:MM, a later day with its weekday, the basis short, nothing without an estimate" {
  export TZ=UTC
  local today later
  today="$(date -d 'today 00:05' +%s)"; later=$((today + 2 * 86400))
  bench_eta "{\"session_id\":\"a\",\"finished\":false,\"eta_epoch\":$today,\"basis\":\"session-median(3)\"}" \
    "{\"session_id\":\"b\",\"finished\":false,\"eta_epoch\":$later,\"basis\":\"default\"}" \
    '{"session_id":"c","finished":false,"eta_epoch":null,"basis":null}' \
    "{\"session_id\":\"d\",\"finished\":true,\"eta_epoch\":$today,\"basis\":\"default\"}" \
    "{\"session_id\":\"e\",\"finished\":false,\"eta_epoch\":$today}"
  run eta_cells
  assert_success
  assert_line $'a\t00:05 s3\t'"$today"
  assert_line $'b\t'"$(date -d @"$later" +%a)"$' 00:05 default\t'"$later"
  assert_line $'e\t00:05\t'"$today"
  [ "${#lines[@]}" -eq 3 ]
  # fleet-bench missing or failing is an empty board column, never a failed tick
  FLEET_BENCH=/nonexistent run eta_cells
  assert_success
  assert_output ''
}

@test "board_cells: ETA is joined by session id, - when fleet-bench has none for it" {
  printf 'sid-45\t21:30 s3\n' > "$SANDBOX/eta"
  run board_cells "$SANDBOX/eta" < <(age_row 45; age_row 192)
  assert_line --regexp $'^sid-45\t.*\tbusy\t21:30 s3\t'
  assert_line --regexp $'^sid-192\t.*\t3h12m\tbusy\t-\t'
  # negative control: with no estimates every row reads -
  run board_cells < <(age_row 45)
  assert_line --regexp $'^sid-45\t.*\t45m\tbusy\t-\t'
}

@test "transitions: a re-estimated ETA is not a change" {
  { cells a s-a pass WORKING; printf '\t20:00 default\n'; } | paste -sd '' > "$SANDBOX/prev"
  { cells a s-a pass WORKING; printf '\t21:30 session(2)\n'; } | paste -sd '' > "$SANDBOX/cur"
  run transitions "$SANDBOX/prev" "$SANDBOX/cur"
  assert_output ''
  # an old watch.state with no eta column lines up with the new one
  cells a s-a pass WORKING > "$SANDBOX/prev"
  run transitions "$SANDBOX/prev" "$SANDBOX/cur"
  assert_output ''
}

@test "end to end: tick puts the session's ETA in the state document, and its moving is not a change" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  bench_eta "{\"session_id\":\"sid-9\",\"finished\":false,\"eta_epoch\":$(( $(date +%s) + 2 * 86400 )),\"basis\":\"project-median(12)\"}"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [[ "$(jq -r '.sessions[0].eta' "$doc")" =~ ^[A-Z][a-z]{2}\ [0-9]{2}:[0-9]{2}\ p12$ ]]
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]
}

@test "board_cells: AGE reads as minutes, hours, days, and - when the start is unknown" {
  run board_cells < <(age_row 45; age_row 192; age_row 3125; age_row -)
  assert_success
  assert_line --regexp $'^sid-45\t.*\t5m\t45m\tbusy\t-\t-\t-\t-\t-\tbusy\t-$'
  assert_line --regexp $'^sid-192\t.*\t5m\t3h12m\tbusy\t-\t-\t-\t-\t-\tbusy\t-$'
  assert_line --regexp $'^sid-3125\t.*\t5m\t2d4h\tbusy\t-\t-\t-\t-\t-\tbusy\t-$'
  assert_line --regexp $'^sid--\t.*\t5m\t-\tbusy\t-\t-\t-\t-\t-\tbusy\t-$'
}

@test "board_cells: the row's project is the last cell, and - when it has none (negative control)" {
  run board_cells < <(time_row WORKING 0 0 0 0 | awk -F'\t' -v OFS='\t' '{ $51 = "trader"; print }')
  assert_output --regexp $'\tbusy\ttrader$'
  run board_cells < <(time_row WORKING 0 0 0 0)
  assert_output --regexp $'\tbusy\t-$'
}

@test "board_cells: PRS, WORK, the largest WAIT, TASK, and WHY as the last action on a WORKING row" {
  run board_cells < <(time_row WORKING 190 300 60 620 'Bash: Commit P3')
  assert_success
  assert_output --regexp $'\tbusy\t-\t2/3\t3h\tparked 10h\tthe-topic\tCommit P3\t-$'
  run board_cells < <(time_row WORKING 45 90 300 60 'Read')
  assert_output --regexp $'\t2/3\t45m\tyou 5h\tthe-topic\tRead\t-$'
  # a tie goes to jobs: something was running, so it is not the session sitting still
  run board_cells < <(time_row WORKING 0 120 120 120)
  assert_output --regexp $'\t2/3\t-\tjobs 2h\tthe-topic\tbusy\t-$'
  run board_cells < <(time_row WORKING 0 120 120 120 - 300 50)
  assert_output --regexp $'\t2/3\t-\tgate 5h\tthe-topic\tbusy\t-$'
  run board_cells < <(time_row WORKING 0 120 120 120 - 50 300)
  assert_output --regexp $'\t2/3\t-\ttest 5h\tthe-topic\tbusy\t-$'
  # a tie goes to the gate ahead of the test, and the test ahead of jobs
  run board_cells < <(time_row WORKING 0 120 120 120 - 120 120)
  assert_output --regexp $'\t2/3\t-\tgate 2h\tthe-topic\tbusy\t-$'
  run board_cells < <(time_row WORKING 0 120 120 120 - 0 120)
  assert_output --regexp $'\t2/3\t-\ttest 2h\tthe-topic\tbusy\t-$'
  run board_cells < <(time_row WORKING 0 0 0 0)
  assert_output --regexp $'\t-\t-\tthe-topic\tbusy\t-$'
  # any other stage keeps its reason: it says what the stage needs
  run board_cells < <(time_row STALLED 5 5 5 5 'Bash: Commit P3')
  assert_output --regexp $'\tbusy\t-$'
}

@test "eta_cells: a calibrated basis is shortened like a plain one" {
  export TZ=UTC
  bench_eta "{\"session_id\":\"a\",\"finished\":false,\"eta_epoch\":$(date +%s),\"basis\":\"project-median(34) x1.15 (n=70)\"}"
  run eta_cells
  assert_output --regexp $'^a\t[0-9]{2}:[0-9]{2} p34\t[0-9]+$'
}

@test "overdue_of: a phase worked twice its estimate and the floor is overdue, on the session running it; a queued phase, a landing wait or a night on the human is not (ar-528)" {
  local now=1800000000
  cat > "$SANDBOX/rows" <<'J'
{"session_id":"a","target":"lab/a:1","next_phase":"P2 build","active_min":131}
{"session_id":"young","target":"lab/young:1","next_phase":"P2","active_min":500}
{"session_id":"floor","target":"lab/floor:1","next_phase":"P2","active_min":500}
{"session_id":"done","target":"lab/done:1","next_phase":null,"active_min":500}
{"session_id":"q","target":"lab/q:1","next_phase":"P2","phase_queued":true,"active_min":500}
{"session_id":"w","target":"lab/w:1","next_phase":"P2","wait_min":12,"active_min":500}
{"session_id":"lq","target":"lab/lq:1","next_phase":"P2","landing_queue":2,"active_min":500}
{"session_id":"lq0","target":"lab/lq0:1","next_phase":"P2","landing_queue":0,"active_min":500}
{"session_id":"lqp","target":"lab/lqp:1","next_phase":"P2","phase_runner":"lab/lqrun","active_min":0,"phases":[{"state":"done","name":"P1"},{"state":"open","name":"P2 held item"}]}
{"session_id":"lqrun","target":"lab/lqrun:1","landing_queue":3,"active_min":95}
{"session_id":"night","target":"lab/night:1","next_phase":"P2","active_min":79}
{"session_id":"nobase","target":"lab/nobase:1","next_phase":"P2","active_min":500}
{"session_id":"plan","target":"lab/plan:1","next_phase":"P2","phase_runner":"lab/run","active_min":0,"phases":[{"state":"done","name":"P1"},{"state":"open","name":"P2 held item"}]}
{"session_id":"run","target":"lab/run:1","active_min":95}
J
  line() { printf '{"session_id":"%s","phases_done":%s,"phases_total":4,"finished":%s,"phase_min":%s,"phase_since_epoch":%s,"phase_active_base":%s,"basis":"b"}\n' "$@"; }
  { line a 1 false 40 $((now - 200 * 60)) 50        # 81m worked of 200m open
    line young 1 false 40 $((now - 79 * 60)) 0      # under 2x its estimate, even counting it all
    line floor 1 false 20 $((now - 59 * 60)) 0      # 2x is 40m, the floor 60m
    line done 4 true 40 $((now - 500 * 60)) 0       # every box ticked
    line q 1 false 40 $((now - 500 * 60)) 0         # its item waits on a gate: nothing works it yet
    line w 1 false 40 $((now - 500 * 60)) 0         # waiting its landing turn
    line lq 1 false 40 $((now - 500 * 60)) 0        # its PR carries the landing-queue label, no gate live: wait_min null (ar-8854)
    line lq0 1 false 40 $((now - 500 * 60)) 0       # an empty depth is still a landing wait (a train or the slot holder), not a missing field
    line lqp 1 false 40 $((now - 90 * 60)) 0        # its runner sits in the landing queue: the runner's verdict is dropped
    line night 1 false 40 $((now - 600 * 60)) 0     # 10h open, 79m of it worked: the rest was the human's night
    line nobase 1 false 40 $((now - 500 * 60)) null # no sample of its work time yet
    line plan 1 false 40 $((now - 90 * 60)) 0; } > "$SANDBOX/eta"
  run overdue_of "$now" "$SANDBOX/rows" "$SANDBOX/eta"
  assert_success
  assert_equal "$(jq -c keys <<<"$output")" '["a","run"]'
  assert_equal "$(jq -c .a <<<"$output")" '{"phase":"phase 2/4","name":"P2 build","age_min":81,"expected_min":40,"limit_min":80,"escalate_min":60,"basis":"b","plan_target":"lab/a:1"}'
  # the plan's open phase is an item running in another session: the verdict is that session's (ar-1497),
  # aged by its whole work time but never past the phase's wall-clock age
  assert_equal "$(jq -c '.run | [.name, .plan_target, .age_min]' <<<"$output")" '["P2 held item","lab/plan:1",90]'
  : > "$SANDBOX/eta"
  run overdue_of "$now" "$SANDBOX/rows" "$SANDBOX/eta"
  assert_success
  assert_output '{}'
}

@test "--write: a session says who started it (by, its item's origin) and carries its overdue verdict; an unread fleet-bench eta is named unreadable" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json" since=$(( $(date +%s) - 200 * 60 ))
  bench_eta "{\"session_id\":\"sid-9\",\"phases_done\":1,\"phases_total\":2,\"finished\":false,\"phase_min\":40,\"phase_since_epoch\":$since,\"phase_active_base\":0,\"basis\":\"b\"}"
  PANEL_TIME='{"work_min":150,"jobs_min":60,"human_min":600,"parked_min":90}' panel "$SANDBOX/wt" "$SANDBOX/plan.md"   # 210m worked
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  [ "$(jq -r '.sessions[0].by' "$doc")" = hand ]   # no item: the human's
  queue_item running lab:s1
  sed -i 's/^from: human/from: human\norigin: run/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  [ "$(jq -r '.sessions[0].by' "$doc")" = dispatch ]
  [ "$(jq -r '.sessions[0].item.origin' "$doc")" = null ]   # one field: the item's raw origin is not copied
  [ "$(jq -r '.sessions[0].overdue | "\(.phase) \(.expected_min) \(.age_min >= 200)"' "$doc")" = 'phase 2/2 40 true' ]
  [ "$(jq -r '.sessions[0].active_min' "$doc")" = 210 ]   # the human's 600m and 90m parked never count
  jq -e '(.unreadable // []) | index("fleet-bench eta") | not' "$doc" >/dev/null
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/fleet-bench"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  jq -e '.unreadable | index("fleet-bench eta")' "$doc" >/dev/null
  [ "$(jq -r '.sessions[0].overdue' "$doc")" = null ]
}

@test "active_min: the open gap counts while a job runs, not while it waits on the human or nothing (ar-528)" {
  landed_fixture
  local t='{"work_min":20,"gate_min":5,"test_min":5,"jobs_min":10,"human_min":300}'
  PANEL_TIME="$t" PANEL_JOB=gate panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_equal "$(jq -r .active_min <<<"$output")" 100   # 40m closed plus the hour the gate has run
  PANEL_TIME="$t" PANEL_JOB=human panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_equal "$(jq -r .active_min <<<"$output")" 40
  PANEL_TIME="$t" panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_equal "$(jq -r .active_min <<<"$output")" 40
}

@test "json_rows: the newer fields, with a row that predates them still parsing" {
  run json_rows < <(time_row WORKING 190 300 60 620 'Bash: x' 70 80)
  assert_success
  [ "$(jq -c '.time' <<<"$output")" = '{"work_min":190,"gate_min":70,"test_min":80,"jobs_min":300,"human_min":60,"parked_min":620}' ]
  [ "$(jq -c '[.compactions, .topic, .doing, .said, .prs]' <<<"$output")" = '[4,"the-topic","Bash: x","said it",[]]' ]
  run json_rows < <(age_row 45)
  assert_success
  [ "$(jq -c '[.time.work_min, .time.gate_min, .compactions, .topic, .prs]' <<<"$output")" = '[0,0,0,null,[]]' ]
}

@test "explain: one session's task, time, plan, PRs, action and blockers, by any name for it" {
  explain_state
  run explain s1
  assert_success
  assert_line --regexp '^lab/s1:1  WORKING  \(state 3m old\)$'
  assert_line 'task     the-topic'
  assert_line 'time     open 24h: 3h work, 2h gate, 30m test, 5h jobs, 45m you, 10h parked; idle 12m now; 4 compactions'
  assert_line 'plan     2/5, next: Phase 3: board'
  assert_line 'branch   feat/x (PR #9)'
  assert_line 'PRs      1 merged of 3'
  assert_line '  o/one#7  open'
  assert_line '  o/two#9  merged  Fri 12:00'
  assert_line '  o/two#8  unknown'
  assert_line 'doing    Bash: Run the gate'
  assert_line 'said     Gate is running.'
  assert_line '  - 2 dirty file(s)'
  for who in lab/s1:1 s1:1 sid-1; do run explain "$who"; assert_success; done
}

@test "explain: a name that matches nothing, a missing argument and no state document are errors" {
  explain_state
  run explain nobody
  assert_failure 2
  assert_output --partial "matches 'nobody'"
  run explain
  assert_failure 2
  STATE_FILE="$SANDBOX/absent"
  run explain s1
  assert_failure 1
}

@test "explain: a row written before the newer fields still prints" {
  explain_state
  jq '.sessions[0] |= del(.time, .prs, .compactions, .topic, .doing, .said)' "$STATE_FILE" > "$STATE_FILE.n" && mv "$STATE_FILE.n" "$STATE_FILE"
  run explain s1
  assert_success
  assert_line 'time     open 24h: 0m work, 0m gate, 0m test, 0m jobs, 0m you, 0m parked; idle 12m now; 0 compactions'
  assert_line 'PRs      0 merged of 0'
}

@test "end to end: the state row carries a session's PRs, time and last action" {
  landed_fixture
  pr_transcript "$SANDBOX/t.jsonl"
  local since=$(( $(date +%s) - 60 ))
  printf '#!/usr/bin/env bash\necho %q\n' \
    "{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"busy\",\"plan_mode\":false,\"session_id\":\"sid-9\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$since,\"started_at\":$since,\"context_tokens\":5,\"plan_file\":\"\",\"edited_files\":[],\"transcript\":\"$SANDBOX/t.jsonl\",\"summary\":\"the-topic\",\"time_use\":{\"work_min\":190,\"gate_min\":900,\"test_min\":7,\"jobs_min\":5,\"human_min\":5,\"parked_min\":620},\"doing\":\"Bash: Run the gate\",\"said\":\"Going.\",\"compactions\":2}" \
    > "$SANDBOX/bin/agent-panel"
  printf -- '-\t7\tMERGED\tPASS\t-\t-\t2026-10-30T12:00:00Z\n' > "$LEDGER_DIR/prs_o_one.tsv"
  printf -- '-\t9\tOPEN\tNONE\t-\t-\n' > "$LEDGER_DIR/prs_o_two.tsv"
  export XDG_CACHE_HOME="$SANDBOX/xdg"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.prs[].number, .time.gate_min, .time.test_min, .time.parked_min, .compactions, .doing]' <<<"$output")" = '[7,9,900,7,620,2,"Bash: Run the gate"]' ]
}

@test "end to end: a tick that cannot read agent-panel or the PR store keeps the last stage cells and logs nothing" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/state.ok"
  cp "$SANDBOX/bin/agent-panel" "$SANDBOX/panel.ok"
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '["agent-panel"]' ]
  cmp "$SANDBOX/state.ok" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]

  # the store stale: every PR would read "-", which is a blink, not a change
  cp "$SANDBOX/panel.ok" "$SANDBOX/bin/agent-panel"
  touch "$LEDGER_DIR/PRS_FAIL"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  jq -r '.unreadable[]' "$doc" | grep -q '^PR store (.*/origin)$'
  cmp "$SANDBOX/state.ok" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]
}

@test "end to end: a source that fails for one repo holds only that repo's rows; every other row still logs (ar-1116)" {
  landed_fixture
  local oid line1
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # a second session, s2 (sid-8), in a clone of another repo
  git init -q --bare "$SANDBOX/origin2.git"
  git clone -q "$SANDBOX/origin2.git" "$SANDBOX/wt2" 2>/dev/null
  git -C "$SANDBOX/wt2" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/wt2" push -q origin HEAD:main 2>/dev/null
  line1="$("$SANDBOX/bin/agent-panel")"
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' "$line1" \
    "$(jq -c --arg c "$SANDBOX/wt2" '.target = "lab/s2:1" | .pane = "lab/%8" | .session_id = "sid-8" | .cwd = $c | .plan_file = ""' <<<"$line1")" \
    > "$SANDBOX/bin/agent-panel"
  # the store answers for wt, and for wt2 only while its PRS_FAIL_ file is absent
  printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$oid" > "$LEDGER_DIR/prs.tsv"
  local down="$LEDGER_DIR/PRS_FAIL_origin2"
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(cut -f1 "$FLEET_SHEPHERD_DIR/watch.state" | sort | paste -sd' ')" = 'sid-8 sid-9' ]
  grep -P '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state" > "$SANDBOX/s2.ok"

  touch "$down"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  "$REPO_ROOT/.local/bin/fleet-sessions" label s2 +quality:reviewing >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -r '.unreadable | length' "$doc")" = 1 ]
  jq -r '.unreadable[]' "$doc" | grep -q '^PR store (.*/origin2)$'
  # the doc marks the row a failed source fed blind, so fleet-bench never counts it as a stall (ar-5878)
  [ "$(jq -c '.sessions[] | select(.session_id == "sid-8") | .blind' "$doc")" = true ]
  [ "$(jq -c '.sessions[] | select(.session_id == "sid-9") | .blind' "$doc")" = false ]
  run cat "$FLEET_SHEPHERD_DIR/watch.log"
  # s1 read clean, so its change is logged; s2 read a failed source, so it keeps its last cells
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality - -> simplifying$'
  refute_line --partial 's2:1'
  grep -P '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state" | cmp - "$SANDBOX/s2.ok"

  # NEGATIVE CONTROL: the read comes back, and s2's change is logged then, once
  rm "$down"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(grep -c 's2:1  quality - -> reviewing$' "$FLEET_SHEPHERD_DIR/watch.log")" = 1 ]
  [ "$(jq -c '[.sessions[] | .blind] | unique' "$doc")" = '[false]' ]
  [ "$(wc -l < "$FLEET_SHEPHERD_DIR/watch.log")" -eq 2 ]

  # agent-panel exit 3 lists s1 only: s1's change is logged, s2 is a gap, not gone
  printf '#!/usr/bin/env bash\necho %q\nexit 3\n' "$line1" > "$SANDBOX/bin/agent-panel"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 -quality:simplifying >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '["agent-panel"]' ]
  run cat "$FLEET_SHEPHERD_DIR/watch.log"
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality simplifying -> -$'
  refute_line --partial 's2:1  gone'
  grep -qP '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state"
}

@test "keep_blind: a blind row keeps its last cells, + keeps unlisted rows, * keeps them all" {
  printf 'a\ts1:1\told\nb\ts2:1\told\nc\ts3:1\told\n' > "$SANDBOX/prev"
  printf 'a\ts1:1\tnew\nb\ts2:1\tnew\nd\ts4:1\tnew\n' > "$SANDBOX/cur"
  # b's source failed: b keeps old; c left and d is new, as read
  echo b > "$SANDBOX/blind"
  run keep_blind "$SANDBOX/prev" "$SANDBOX/cur" "$SANDBOX/blind"
  assert_output "$(printf 'a\ts1:1\tnew\nb\ts2:1\told\nd\ts4:1\tnew')"
  # a blind row never seen before waits for a good read
  echo d > "$SANDBOX/blind"
  run keep_blind "$SANDBOX/prev" "$SANDBOX/cur" "$SANDBOX/blind"
  assert_output "$(printf 'a\ts1:1\tnew\nb\ts2:1\tnew')"
  # a session list read with a gap: c is not gone
  echo + > "$SANDBOX/blind"
  run keep_blind "$SANDBOX/prev" "$SANDBOX/cur" "$SANDBOX/blind"
  assert_output "$(printf 'a\ts1:1\tnew\nb\ts2:1\tnew\nd\ts4:1\tnew\nc\ts3:1\told')"
  # the local agent-panel failed: every row is the last good state
  echo '*' > "$SANDBOX/blind"
  run keep_blind "$SANDBOX/prev" "$SANDBOX/cur" "$SANDBOX/blind"
  assert_output "$(cat "$SANDBOX/prev")"
}

@test "an ask counts only for the Claude session that asked, never by tmux session name" {
  ASK_ROOT="$HOME/.agent/asks"; mkdir -p "$ASK_ROOT/demo"
  printf 'id: a\nstatus: pending\nsession: dotfiles\nclaude_session: sid-asker\n' > "$ASK_ROOT/demo/a.md"
  run asks_for sid-asker
  assert_output a
  run asks_for sid-neighbour
  assert_output ''
  # an ask with no owner blocks nobody, including a later session that reuses its tmux name
  printf 'id: b\nstatus: pending\nsession: dotfiles\nclaude_session: \n' > "$ASK_ROOT/demo/b.md"
  printf 'id: c\nstatus: pending\nsession: dotfiles\n' > "$ASK_ROOT/demo/c.md"
  run asks_for sid-neighbour
  assert_output ''
  run asks_for ''
  assert_output ''
  printf 'id: d\nstatus: answered\nsession: dotfiles\nclaude_session: sid-asker\n' > "$ASK_ROOT/demo/d.md"
  run asks_for sid-asker
  assert_output a
  # agent-ask decides what is pending and what is parked: a parked ask still holds its session, which waits on
  # the human's later step (ar-7872), and pending_asks marks it with its date; one whose date has passed is plain pending
  printf 'id: e\nstatus: pending\nsession: dotfiles\nclaude_session: sid-asker\nparked_until: 2999-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/e.md"
  printf 'id: f\nstatus: pending\nsession: dotfiles\nclaude_session: sid-asker\nparked_until: 2000-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/f.md"
  run sort <<<"$(asks_for sid-asker)"
  assert_output "$(printf 'a\ne\nf')"
  run parked_of a,e,f
  assert_output 1
  run parked_of a,f
  assert_output 0
  # a blocker ask is every session's it names, each owner line, not only its first
  printf 'id: g\nstatus: pending\nsession: dotfiles\nclaude_session: sid-one\nclaude_session: sid-two\n' > "$ASK_ROOT/demo/g.md"
  run asks_for sid-two
  assert_output g
  # a store that cannot be read is a failed read, never an empty one; no store is no asks
  : > "$HOME/not-a-dir"
  ASK_ROOT="$HOME/not-a-dir" run pending_asks
  assert_failure
  assert_output ''
  ASK_ROOT="$HOME/no-store" run pending_asks
  assert_success
  assert_output ''
  # A pass's one read of the store is the answer, an empty read included.
  PENDING_ASKS=$'sid-asker\tother' run asks_for sid-asker
  assert_output other
  PENDING_ASKS='' run asks_for sid-asker
  assert_output ''
}

@test "--write: an audit ask carries audit_of into the state document, any other ask carries none" {
  landed_fixture
  PANEL_STATUS=shell panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'plain?' >/dev/null
  env -u CLAUDE_CODE_SESSION_ID "$AGENT_ASK" post --project demo --kind approval --audit-of q1 \
    --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?' >/dev/null
  local doc="$XDG_STATE_HOME/fleet/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.asks | length' "$doc")" = 2 ]
  [ "$(jq -r '[.asks[] | select(.audit_of == "q1")] | length' "$doc")" = 1 ]
  [ "$(jq -r '[.asks[] | select(has("audit_of") | not)] | length' "$doc")" = 1 ]
}

@test "--write: the state document holds the --json rows, their activity, and pending asks" {
  landed_fixture
  PANEL_STATUS=shell panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 \
    --options 'a=ship|b=hold' --recommend a 'ship it?' >/dev/null
  local doc="$XDG_STATE_HOME/fleet/state.json"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  # stdout is the --json contract, so fleet-bench sample can read it unchanged
  [ "$(jq -r .session_id <<<"$output")" = sid-9 ]
  [ "$(jq -r .activity <<<"$output")" = shell ]
  [ "$(jq -r .schema "$doc")" = 2 ]
  [ "$(jq -r '.sessions | length' "$doc")" = 1 ]
  [ "$(jq -r '.sessions[0].activity' "$doc")" = shell ]
  # its own ask outranks the background shell: the agent-12 shape from 2026-10-28
  [ "$(jq -r '.sessions[0].bucket' "$doc")" = NEEDS ]
  [ "$(jq -r '.sessions[0].reason' "$doc")" = '1 pending ask(s), carrying on' ]
  [ "$(jq -r '.sessions[0].asks' "$doc")" = 1 ]
  [ "$(jq -r '.sessions[0].blockers[0]' "$doc")" = "open ask $(jq -r '.asks[0].id' "$doc")" ]
  [ "$(jq -r '.asks[0].question' "$doc")" = 'ship it?' ]
  [ "$(jq -r '.asks[0].session' "$doc")" = s1 ]
  # hub Home joins an ask to its session by this id, never by the tmux name above
  [ "$(jq -r '.asks[0].claude_session' "$doc")" = sid-9 ]
  [ "$(jq -r '.asks[0].claude_session' "$doc")" = "$(jq -r '.sessions[0].session_id' "$doc")" ]
  # what hub_core::home::needs scores and shows: the judge's verdict and the recommendation
  [ "$(jq -r '.asks[0].recommend' "$doc")" = a ]
  [ "$(jq -r '.asks[0] | has("judge")' "$doc")" = true ]
  [ "$(jq -r '.unreadable | length' "$doc")" = 0 ]
  # no temp file left beside it
  [ "$(find "$XDG_STATE_HOME/fleet" -name '.state.*' | wc -l)" = 0 ]
}

@test "--write: rows and asks past the 128 KB one-argument cap still build the document" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json" q
  q="$(head -c 70000 /dev/zero | tr '\0' q)"
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 --context "$q" 'ship it?' >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-8 "$AGENT_ASK" post --project demo --session s2 --context "$q" 'hold it?' >/dev/null
  [ "$("$AGENT_ASK" list --all --pending | wc -c)" -gt 131072 ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.asks | length' "$doc")" = 2 ]
}

@test "--write: a dispatch hold past its limit rides along as the Stopped line; none is an empty list" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  printf '#!/usr/bin/env bash\n[ "$*" = "stopped --json" ] && cat "$HOME/stopped.json" 2>/dev/null && exit 1; exit 0\n' > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -c .stopped "$doc")" = '[]' ]
  echo '{"runner":"fleet-dispatch","since":1000,"why":"load 40","line":"Dispatch stopped 2h: load 40. Clears when the machine'"'"'s load falls."}' > "$HOME/stopped.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.stopped[0].line' "$doc")" = "Dispatch stopped 2h: load 40. Clears when the machine's load falls." ]
  [ "$(jq -r '.stopped[0].since' "$doc")" = 1000 ]
}

@test "--write: publishes the document to node_exporter as fleet_sessions.prom" {
  landed_fixture
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  # the clone's project is its checkout's name, with no project map in the sandbox
  run grep '^agent_session_context_tokens' "$PROM_TEXTFILE_DIR/fleet_sessions.prom"
  assert_output 'agent_session_context_tokens{target="lab/s1:1",project="wt",bucket="LANDED"} 5'
  run grep -c '^agent_sessions{' "$PROM_TEXTFILE_DIR/fleet_sessions.prom"
  assert_output 7
  # the document carries the same counts, every bucket named, for the feed to publish
  assert_equal "$(jq -c '.counts | [.LANDED, .STALLED, length]' "$XDG_STATE_HOME/fleet/state.json")" '[1,0,7]'
}

@test "--write: a machine without the fleet lease writes the document but no fleet_sessions.prom (ar-4375)" {
  landed_fixture
  mkdir -p "$PROM_TEXTFILE_DIR"
  rm "$SANDBOX/lease-held"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ -e "$XDG_STATE_HOME/fleet/state.json" ]
  [ ! -e "$PROM_TEXTFILE_DIR/fleet_sessions.prom" ]
  # negative control: the holder publishes
  : > "$SANDBOX/lease-held"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ -e "$PROM_TEXTFILE_DIR/fleet_sessions.prom" ]
}

@test "--write: the shepherd pass (label shepherd) is listed with its label but counted nowhere" {
  landed_fixture
  mkdir -p "$PROM_TEXTFILE_DIR" "$FLEET_SHEPHERD_DIR/labels"
  printf 'manual\nshepherd\n' > "$FLEET_SHEPHERD_DIR/labels/sid-9"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  local doc="$XDG_STATE_HOME/fleet/state.json"
  assert_equal "$(jq -c '.sessions[0].labels' "$doc")" '["manual","shepherd"]'
  assert_equal "$(jq -c '.counts | [.LANDED, add]' "$doc")" '[0,0]'
  run grep -c '^agent_session_idle_minutes{' "$PROM_TEXTFILE_DIR/fleet_sessions.prom"
  assert_output 0
  # negative control: manual alone is an agent session the shepherd leaves alone, still counted
  echo manual > "$FLEET_SHEPHERD_DIR/labels/sid-9"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_equal "$(jq -c '.counts | [.LANDED, add]' "$doc")" '[1,1]'
}

@test "sessions_prom: one series per fact a session has, never a guessed 0 for one it lacks" {
  state_doc
  run sessions_prom "$SANDBOX/state.json"
  assert_success
  assert_output "$(cat <<'PROM'
# HELP agent_session_context_tokens Context tokens the session holds.
# TYPE agent_session_context_tokens gauge
agent_session_context_tokens{target="hub/dot\"files:1",project="dotfiles",bucket="NEEDS"} 9
agent_session_context_tokens{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 120000
# HELP agent_session_idle_minutes Minutes since the session went idle, by agent-panel.
# TYPE agent_session_idle_minutes gauge
agent_session_idle_minutes{target="hub/dot\"files:1",project="dotfiles",bucket="NEEDS"} 40
agent_session_idle_minutes{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 3
# HELP agent_session_age_minutes Minutes since the session started.
# TYPE agent_session_age_minutes gauge
agent_session_age_minutes{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 95
# HELP agent_session_phases_done Phases ticked in the plan checklist of the session.
# TYPE agent_session_phases_done gauge
agent_session_phases_done{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 1
# HELP agent_session_phases_total Phases in the plan checklist of the session.
# TYPE agent_session_phases_total gauge
agent_session_phases_total{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 4
# HELP agent_session_behind Commits the branch of the session is behind its base.
# TYPE agent_session_behind gauge
agent_session_behind{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 2
# HELP agent_session_dirty Uncommitted files in the worktree of the session.
# TYPE agent_session_dirty gauge
agent_session_dirty{target="hub/dot\"files:1",project="dotfiles",bucket="NEEDS"} 0
agent_session_dirty{target="lab/game-agent-2:1",project="game-agent-2",bucket="WORKING"} 5
# HELP agent_session_info Joins a session target to its Claude Code session_id; always 1.
# TYPE agent_session_info gauge
agent_session_info{target="lab/game-agent-2:1",project="game-agent-2",session_id="s-123"} 1
# HELP agent_sessions Live sessions per fleet-sessions bucket.
# TYPE agent_sessions gauge
agent_sessions{bucket="CHAT"} 0
agent_sessions{bucket="DONE"} 0
agent_sessions{bucket="LANDED"} 0
agent_sessions{bucket="NEEDS"} 1
agent_sessions{bucket="PARKED"} 0
agent_sessions{bucket="STALLED"} 0
agent_sessions{bucket="WORKING"} 1
# HELP agent_session_bucket Place of a bucket in the order that needs the human first (0 is first), with its finished and in-progress flags.
# TYPE agent_session_bucket gauge
agent_session_bucket{bucket="NEEDS",finished="0",in_progress="1"} 0
agent_session_bucket{bucket="DONE",finished="1",in_progress="0"} 1
agent_session_bucket{bucket="WORKING",finished="0",in_progress="1"} 2
# HELP agent_sessions_unlinked Live sessions with no agent-queue item, by the item_of join.
# TYPE agent_sessions_unlinked gauge
agent_sessions_unlinked 1
# HELP agent_asks_open Pending asks waiting on the human.
# TYPE agent_asks_open gauge
agent_asks_open 2
PROM
)"
}

@test "sessions_prom: asks that could not be read are left out, not counted as none" {
  state_doc
  jq '.unreadable = ["agent-ask"] | .asks = []' "$SANDBOX/state.json" > "$SANDBOX/s2.json"
  run sessions_prom "$SANDBOX/s2.json"
  assert_success
  assert_line '# TYPE agent_asks_open gauge'
  refute_line --regexp '^agent_asks_open '
}

@test "--write: an unreadable agent-panel is named, not passed off as an empty fleet" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.unreadable[0]' "$XDG_STATE_HOME/fleet/state.json")" = agent-panel ]
}

# A fake agent browser: a process whose arguments carry `-profile <dir>`, as Playwright launches Firefox. $1 is the
# profile dir, $2 how many minutes ago its history was last written.
fake_browser() {
  local prof="$1" ago="$2"
  mkdir -p "$prof"; touch -d "$ago minutes ago" "$prof/places.sqlite-wal"
  python3 -c 'import time; time.sleep(300)' firefox -profile "$prof" &
  LIVE_PIDS="${LIVE_PIDS:-} $!"
}

@test "tick closes agent Playwright browsers idle over 1h and the surplus past 4 once idle 10m (ar-6856)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  export AGENT_BROWSER_ROOT="$SANDBOX/ms-playwright"
  local root="$AGENT_BROWSER_ROOT" i
  # 61m idle is closed, 59m is past the cap; five used within 5m all stay, though that is one over the cap;
  # two used 11m and 12m ago are past the cap and its grace; the human's own profile is left
  fake_browser "$root/mcp-firefox-idle" 61
  fake_browser "$root/mcp-firefox-edge" 59
  for i in 1 2 3 4 5 11 12; do fake_browser "$root/mcp-firefox-m$i" "$i"; done
  fake_browser "$SANDBOX/human-profile" 500
  # a content process of a browser is no browser of its own
  python3 -c 'import time; time.sleep(300)' firefox -contentproc -profile "$root/mcp-firefox-m1" &
  LIVE_PIDS="${LIVE_PIDS:-} $!"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick 2>"$SANDBOX/tick.err"
  # the closing line is logged before the kill, so the log is the proof and nothing waits on a process
  grep -q "closed agent browser .*mcp-firefox-idle).*: idle 61m" "$SANDBOX/tick.err"
  grep -q "closed agent browser .*mcp-firefox-edge).*: over the cap of 4" "$SANDBOX/tick.err"
  grep -q "closed agent browser .*mcp-firefox-m11).*: over the cap of 4" "$SANDBOX/tick.err"
  grep -q "closed agent browser .*mcp-firefox-m12).*: over the cap of 4" "$SANDBOX/tick.err"
  [ "$(grep -c 'closed agent browser' "$SANDBOX/tick.err")" = 4 ]
  run ! grep -q "human-profile" "$SANDBOX/tick.err"
}

@test "a verb's --help prints the usage and writes no ledger entry (ar-9604)" {
  # 2026-12-13: `fleet-sessions escalate --help` died on 'state.sh line 89: $2: unbound variable'.
  local before
  mkdir -p "$FLEET_SHEPHERD_DIR"
  before="$(ls -A "$FLEET_SHEPHERD_DIR")"
  for verb in escalate mark nudged label explain close tick --fresh; do
    for flag in --help -h; do
      run "$REPO_ROOT/.local/bin/fleet-sessions" "$verb" "$flag"
      assert_success
      assert_output --partial 'fleet-sessions escalate <sid> <fact>'
      refute_output --partial 'unbound variable'
    done
  done
  [ "$(ls -A "$FLEET_SHEPHERD_DIR")" = "$before" ]
  # stages hands --help to fleet-stages.py, whose own usage it prints
  run "$REPO_ROOT/.local/bin/fleet-sessions" stages --help
  assert_success
  assert_output --partial 'usage: fleet-sessions stages'
  refute_output --partial 'fleet-sessions escalate <sid> <fact>'
}

@test "escalate and mark missing their fact say their usage, exit 2, and write nothing (ar-9604)" {
  run escalate sid-1
  assert_failure 2
  assert_output 'usage: fleet-sessions escalate <sid> <fact>'
  run mark sid-1
  assert_failure 2
  assert_output 'usage: fleet-sessions mark <sid> <fact>'
  [ ! -e "$FLEET_SHEPHERD_DIR/sid-1" ]
}
