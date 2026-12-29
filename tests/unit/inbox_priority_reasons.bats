#!/usr/bin/env bats
# agentctl-inbox-triage priority_batch (--reasons): a row whose model answer names another
# level gets its own level's closest reason on the second ask (ask 90S7AX), so it stops being
# a prio_default re-asked every night. Sourced with ask/pt stubbed, so it runs without a built notes.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  : >"$LOG/pt"   # no write reads as an empty log, so the base fails on the missing tag, not a missing file
  say() { printf '%s\n' "$*" >>"$LOG/say"; }
  answered() { return 0; }
  ask() { :; }
  pt() { printf '%s\n' "$*" >>"$LOG/pt"; }
  RETAG='' ONLY='' REASONS=1 TAGGED=0 KEPT=0
}

@test "closest_reason maps each kind (fault, security, work) to the target level's closest slug" {
  run closest_reason fault high
  assert_output 'runtime-fault'
  run closest_reason runtime-fault normal
  assert_output 'fault'
  run closest_reason runtime-fault low
  assert_output 'minor-fault'
  run closest_reason upkeep high
  assert_output 'blocks-work'
  run closest_reason feature low
  assert_output 'upkeep'
  run closest_reason access-hole urgent
  assert_output 'live-exposure'
  run closest_reason live-exposure high
  assert_output 'access-hole'
}

@test "priority_batch --reasons writes the kept level's closest reason when the second ask still names another level" {
  local calls=0
  ask() {
    calls=$((calls + 1))
    printf '%s\n' "$calls" >>"$LOG/calls"
    # Both asks answer each row at another level than its #high.
    OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "normal", "why": "fault"}\n{"n": 2, "priority": "low", "why": "upkeep"}\nINBOX-TRIAGE-END'
  }
  local batch='[
    {"id":"sc-5","line":1,"text":"the menu flickers","raw":"- [ ] the menu flickers #high <!-- id:sc-5 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"},
    {"id":"sc-6","line":2,"text":"the plan phase in flight","raw":"- [/] the plan phase in flight #high <!-- id:sc-6 -->","priority":"high","untriaged":false,"prio_why":"","state":"doing"}
  ]'
  run priority_batch scratch human "$batch"
  assert_success
  assert_equal "$(wc -l < "$LOG/calls")" '2'
  assert_equal "$(cat "$LOG/pt")" "$(printf '%s\n' 'scratch human tag --why runtime-fault sc-5' 'scratch human tag --why blocks-work sc-6')"
  grep -qF 'sc-5 would go #high -> #normal (#why/fault): --reasons keeps a row'\''s own priority, written #high #why/runtime-fault' "$LOG/say"
  grep -qF 'sc-6 would go #high -> #low (#why/upkeep): --reasons keeps a row'\''s own priority, written #high #why/blocks-work' "$LOG/say"
}

@test "priority_batch --reasons still writes the model's own-level reason when the second ask corrects it" {
  local calls=0
  ask() {
    calls=$((calls + 1))
    if [ "$calls" -eq 1 ]; then
      OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "normal", "why": "feature"}\nINBOX-TRIAGE-END'
    else
      OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "high", "why": "requested"}\nINBOX-TRIAGE-END'
    fi
  }
  local batch='[{"id":"sc-4","line":1,"text":"the save is slow","raw":"- [ ] the save is slow #high <!-- id:sc-4 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"}]'
  run priority_batch scratch agent "$batch"
  assert_success
  assert_equal "$(cat "$LOG/pt")" 'scratch agent tag --why requested sc-4'
  [ ! -e "$LOG/say" ]
}

@test "priority_batch --reasons asks a row again when its slug is not in the reasons list, then keeps its level" {
  local calls=0
  ask() {
    calls=$((calls + 1))
    printf '%s\n' "$calls" >>"$LOG/calls"
    # Both asks answer with a slug no priority-reasons.tsv row has.
    OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "high", "why": "no-such-reason"}\nINBOX-TRIAGE-END'
  }
  local batch='[{"id":"sc-7","line":1,"text":"the menu flickers","raw":"- [ ] the menu flickers #high <!-- id:sc-7 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"}]'
  run priority_batch scratch agent "$batch"
  assert_success
  # One redo and no third ask in the same pass.
  assert_equal "$(wc -l < "$LOG/calls")" '2'
  assert_equal "$(cat "$LOG/pt")" 'scratch agent tag --why blocks-work sc-7'
  grep -qF 'sc-7 answered #why/no-such-reason, which is not on the reasons list: --reasons keeps a row'\''s own priority, written #high #why/blocks-work' "$LOG/say"
}

@test "priority_batch --reasons writes the second ask's own-level reason when the first named an unknown slug" {
  local calls=0
  ask() {
    calls=$((calls + 1))
    if [ "$calls" -eq 1 ]; then
      OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "high", "why": "no-such-reason"}\nINBOX-TRIAGE-END'
    else
      OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "high", "why": "requested"}\nINBOX-TRIAGE-END'
    fi
  }
  local batch='[{"id":"sc-8","line":1,"text":"the save is slow","raw":"- [ ] the save is slow #high <!-- id:sc-8 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"}]'
  run priority_batch scratch agent "$batch"
  assert_success
  assert_equal "$(cat "$LOG/pt")" 'scratch agent tag --why requested sc-8'
  [ ! -e "$LOG/say" ]
}

@test "priority_batch --reasons treats an answer with no why like an unknown slug, and maps an underscored slug to its kind" {
  local calls=0
  ask() {
    calls=$((calls + 1))
    printf '%s\n' "$calls" >>"$LOG/calls"
    OUT=$'INBOX-TRIAGE-START\n{"n": 1, "priority": "high"}\n{"n": 2, "priority": "high", "why": "runtime_fault"}\nINBOX-TRIAGE-END'
  }
  local batch='[
    {"id":"sc-9","line":1,"text":"a","raw":"- [ ] a #high <!-- id:sc-9 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"},
    {"id":"sc-10","line":2,"text":"b","raw":"- [ ] b #high <!-- id:sc-10 -->","priority":"high","untriaged":false,"prio_why":"","state":"open"}
  ]'
  run priority_batch scratch human "$batch"
  assert_success
  assert_equal "$(wc -l < "$LOG/calls")" '2'
  assert_equal "$(cat "$LOG/pt")" "$(printf '%s\n' 'scratch human tag --why blocks-work sc-9' 'scratch human tag --why runtime-fault sc-10')"
}

@test "the runtime-fault reason asks for the live evidence (a red, FAILED or STALLED), so a perf target or refactor does not get it" {
  local line
  line="$(awk -F'\t' '$1 == "runtime-fault"' "$REPO_ROOT/.config/inbox-triage/rules/priority-reasons.tsv")"
  [ "$(printf '%s\n' "$line" | wc -l)" -eq 1 ]
  [ "$(printf '%s' "$line" | awk -F'\t' '{print NF}')" -eq 3 ]
  [[ "$line" == *'FAILED run'* ]]
  [[ "$line" == *'STALLED item'* ]]
  [[ "$line" == *'red check or tripped watch'* ]]
}
