#!/usr/bin/env bats
# agentctl-run budgets (lib/budget.sh): a named call runs on its conf's budget and stops
# itself at it, before the call, with BLOCKED in its state and exit 75.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  RUN="$REPO_ROOT/.local/src/agent-run/agentctl-run"
  CALLS="$HOME/.local/state/agentctl/calls.jsonl"
  mkdir -p "$HOME/.config/agentctl/roles" "$HOME/.config/agentctl/mcp" "$AGENTCTL_CONF_DIR" "$(dirname "$CALLS")"
  printf 'ROLE_DESC="watcher fixture"\nROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=yes\nROLE_MCP=none\nROLE_MCP_DENY=""\nROLE_APPROVE="Read"\n' \
    > "$HOME/.config/agentctl/roles/watcher.role"
  printf '{"mcpServers":{}}\n' > "$HOME/.config/agentctl/mcp/none.json"
  printf 'You are the fixture judge.\n' > "$SANDBOX/policy.md"
  printf 'NAME=judge\nKIND=call\nROLE=watcher\nPROMPT="%s"\nBUDGET_CALL_USD=0.5\nBUDGET_DAY_USD=10\nMAX_CALLS_HOUR=3\n' \
    "$SANDBOX/policy.md" > "$AGENTCTL_CONF_DIR/judge.conf"
  {
    echo '#!/usr/bin/env bash'
    echo "printf '%s\n' \"\$@\" > '$SANDBOX/claude.argv'"
    echo "[ -t 0 ] || cat >/dev/null"
    echo "echo '{\"type\":\"result\",\"result\":\"OK\",\"session_id\":\"s\",\"total_cost_usd\":0.25}'"
  } > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude"
}

# spent <agent> <usd> <at>: one earlier call line
spent() {
  jq -cn --arg a "$1" --argjson c "$2" --arg at "$3" '{agent: $a, at: $at, cost_usd: $c}' >> "$CALLS"
}

@test "under budget, an agent's print call carries its conf's per-call cap and is recorded" {
  run "$RUN" --agent judge -p x
  assert_success
  assert_output OK
  run grep -A1 -x -- --max-budget-usd "$SANDBOX/claude.argv"
  assert_line --index 1 0.5
  run jq -r '.agent' "$CALLS"
  assert_output judge
}

@test "over the day budget, the call is not made: exit 75, the reason, BLOCKED" {
  # Today's first seconds, not "-3 hours": that is yesterday from midnight to 03:00.
  spent judge 6 "$(date -Iseconds -d 'today 00:00:01')"
  spent judge 5 "$(date -Iseconds -d 'today 00:00:02')"
  spent other 50 "$(date -Iseconds)"
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert_output --partial 'over its daily budget: $11 of $10'
  assert [ ! -e "$SANDBOX/claude.argv" ]
  assert_equal "$(cat "$HOME/.local/state/agentctl/judge/last-outcome")" BLOCKED
}

@test "a budget stop holds the name, and the next call let through ends the hold; another gate's hold stays" {
  local st="$HOME/.local/state/agentctl/judge"
  spent judge 11 "$(date -Iseconds -d 'today 00:00:01')"
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert [ -s "$st/held_since" ]
  assert_equal "$(cat "$st/held_why")" "at its budget cap"
  # A called runner writes no outcome line on success, so only the gate can end its hold.
  printf '%s 5 5\n' "$(date +%F)" > "$st/budget-raise"
  run "$RUN" --agent judge -p x
  assert_success
  assert [ ! -e "$st/held_since" ]
  assert [ ! -e "$st/held_why" ]
  # A budget stop that carried an earlier reason is still the budget's hold.
  echo 1 > "$st/held_since"; printf 'no gateway route; at its budget cap' > "$st/held_why"
  run "$RUN" --agent judge -p x
  assert_success
  assert [ ! -e "$st/held_since" ]
  # The negative control: a hold for another reason is that gate's to end.
  echo 1 > "$st/held_since"; printf 'pace' > "$st/held_why"
  run "$RUN" --agent judge -p x
  assert_success
  assert_equal "$(cat "$st/held_why")" pace
}

@test "a call stopped at its per-call cap exits CALLS_RC_CAPPED and records the subtype; a clean one keeps 0" {
  sed -i 's/"result":"OK"/"subtype":"error_max_budget_usd","is_error":true,"result":""/' "$SANDBOX/bin/claude"
  run "$RUN" --agent judge -p x
  assert_failure 76
  assert_equal "$(jq -r .subtype "$CALLS")" error_max_budget_usd
  # The negative control: success is not a cap.
  sed -i 's/"subtype":"error_max_budget_usd","is_error":true,"result":""/"subtype":"success","result":"OK"/' "$SANDBOX/bin/claude"
  run "$RUN" --agent judge -p x
  assert_success
  assert_equal "$(tail -n 1 "$CALLS" | jq -r .subtype)" success
}

@test "a capped reply with no result key, as the claude CLI writes it, still exits CALLS_RC_CAPPED" {
  # The real reply on 2026-11-10 carried no `result` key: it read as non-JSON, lost its subtype,
  # and exited 1, so inbox-triage never halved its batch and every retry hit the same cap.
  sed -i 's/"result":"OK"/"subtype":"error_max_budget_usd","is_error":true,"errors":["Reached maximum budget"]/' "$SANDBOX/bin/claude"
  grep -q error_max_budget_usd "$SANDBOX/bin/claude"
  run "$RUN" --agent judge -p x
  assert_failure 76
  assert_output "Reached maximum budget"
  assert_equal "$(tail -n 1 "$CALLS" | jq -r .subtype)" error_max_budget_usd
  assert_equal "$(tail -n 1 "$CALLS" | jq -r .cost_usd)" 0.25
  # The negative control: another error subtype keeps its text and subtype, and is not a cap.
  sed -i 's/error_max_budget_usd/error_during_execution/' "$SANDBOX/bin/claude"
  run "$RUN" --agent judge -p x
  refute_output --partial '"subtype"'
  assert_output "Reached maximum budget"
  [ "$status" -ne 76 ]
  assert_equal "$(tail -n 1 "$CALLS" | jq -r .subtype)" error_during_execution
}

@test "budget_batch halves on a cap to a floor of 1, grows a quarter after a clean full batch, and never passes max" {
  . "$REPO_ROOT/.local/src/agent-run/lib/budget.sh"
  assert_equal "$(budget_batch t 40)" 40
  budget_batch_note t capped 40; assert_equal "$(budget_batch t 40)" 20
  budget_batch_note t ok 7;      assert_equal "$(budget_batch t 40)" 20
  budget_batch_note t ok 20;     assert_equal "$(budget_batch t 40)" 25
  budget_batch_note t capped 1;  assert_equal "$(budget_batch t 40)" 1
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do budget_batch_note t ok "$(budget_batch t 40)"; done
  assert_equal "$(budget_batch t 40)" 40
}

@test "yesterday's spend does not count against today" {
  spent judge 50 "$(date -Iseconds -d 'yesterday 12:00')"
  run "$RUN" --agent judge -p x
  assert_success
}

@test "at the hourly cap the call is not made; calls older than an hour do not count" {
  spent judge 0 "$(date -Iseconds -d '-2 hours')"
  spent judge 0 "$(date -Iseconds -d '-10 minutes')"
  spent judge 0 "$(date -Iseconds -d '-5 minutes')"
  run "$RUN" --agent judge -p x
  assert_success
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert_output --partial 'rate: 3 calls in the last hour, cap 3'
}

@test "a runner named by its unit gets the default budget and is recorded under that name" {
  AGENTCTL_NAME=dream run "$RUN" --role watcher -p x
  assert_success
  run grep -A1 -x -- --max-budget-usd "$SANDBOX/claude.argv"
  assert_line --index 1 2
  run jq -r '.agent' "$CALLS"
  assert_output dream
  # the day and hour caps every lane runs on (ar-4732), which no conf copies
  AGENTCTL_NAME=dream run "$RUN" --role watcher --explain -p x
  assert_success
  assert_output --partial 'budget:      dream: $2 a call, $0.25 of $1000 today, 1 of 120 calls this hour'
}

@test "an agent's conf budget replaces the parent runner's" {
  spent judge 4 "$(date -Iseconds)"
  BUDGET_DAY_USD=3 BUDGET_CALL_USD=9 AGENTCTL_NAME=fleet-dispatch run "$RUN" --agent judge -p x
  assert_success
  run grep -A1 -x -- --max-budget-usd "$SANDBOX/claude.argv"
  assert_line --index 1 0.5
}

@test "a settings override of runner.<name>.BUDGET_* replaces the conf's budget, and ending it restores the conf's" {
  jq '.settings += [{key: "runner.judge.BUDGET_CALL_USD", type: "float", min: 0, max: 100, scope: "fleet", conf: "runner", label: "j", reader: "t", description: "t"}]' \
    "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json"
  export SETTINGS_REGISTRY="$SANDBOX/settings.json" SETTINGS_OVERRIDES="$SANDBOX/overrides"
  "$REPO_ROOT/.local/bin/settings" set runner.judge.BUDGET_CALL_USD 0.75 >/dev/null
  AGENTCTL_NAME=judge run "$RUN" --agent judge -p x
  assert_success
  run grep -A1 -x -- --max-budget-usd "$SANDBOX/claude.argv"
  assert_line --index 1 0.75
  # the unit's own start env carries the same value (`settings env`), so the two never disagree
  run "$REPO_ROOT/.local/bin/settings" env runner.judge
  assert_output 'export BUDGET_CALL_USD=0.75'
  "$REPO_ROOT/.local/bin/settings" end runner.judge.BUDGET_CALL_USD >/dev/null
  AGENTCTL_NAME=judge run "$RUN" --agent judge -p x
  run grep -A1 -x -- --max-budget-usd "$SANDBOX/claude.argv"
  assert_line --index 1 0.5
}

@test "a malformed budget override row closes the budget, it does not fall back to the conf's looser value" {
  jq '.settings += [{key: "runner.judge.BUDGET_DAY_USD", type: "float", min: 0, max: 5000, scope: "fleet", conf: "runner", label: "j", reader: "t", description: "t"}]' \
    "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json"
  export SETTINGS_REGISTRY="$SANDBOX/settings.json" SETTINGS_OVERRIDES="$SANDBOX/overrides"
  echo "runner.judge.BUDGET_DAY_USD|lots|1|0|hand" > "$SETTINGS_OVERRIDES"
  AGENTCTL_NAME=judge run "$RUN" --agent judge -p x
  assert_failure 75
}

# A call-kind runner's switch (agentctl disable <name>, the Settings page): lib/agent.sh agent_enabled_check.
runner_row() {
  jq '.settings += [{key: "runner.judge.ENABLED", type: "enum", values: ["yes", "no"], scope: "fleet", conf: "runner", label: "j", reader: "t", description: "t"}]' \
    "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json"
  export SETTINGS_REGISTRY="$SANDBOX/settings.json" SETTINGS_OVERRIDES="$SANDBOX/overrides"
}

@test "a call whose conf says ENABLED=no is refused before the harness: exit 75, the switch named, no call recorded" {
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert_output --partial 'judge is off (runner.judge.ENABLED=no)'
  assert [ ! -e "$SANDBOX/claude.argv" ]
  assert [ ! -s "$CALLS" ]
}

@test "an override of runner.<name>.ENABLED switches a call off and ending it switches it back on, both ways round the conf" {
  runner_row
  "$REPO_ROOT/.local/bin/settings" set runner.judge.ENABLED no >/dev/null
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert [ ! -e "$SANDBOX/claude.argv" ]
  "$REPO_ROOT/.local/bin/settings" end runner.judge.ENABLED >/dev/null
  run "$RUN" --agent judge -p x
  assert_success
  assert_output OK
  # a conf that is off, switched on by an override
  echo 'ENABLED=no' >> "$AGENTCTL_CONF_DIR/judge.conf"
  "$REPO_ROOT/.local/bin/settings" set runner.judge.ENABLED yes >/dev/null
  run "$RUN" --agent judge -p x
  assert_success
}

@test "a malformed ENABLED override row refuses the call, and explain still prints" {
  runner_row
  echo "runner.judge.ENABLED|maybe|1||hand" > "$SETTINGS_OVERRIDES"
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert_output --partial 'malformed override row'
  run "$RUN" --agent judge --explain -p x
  assert_success
}

@test "explain prints the budget and what is spent" {
  spent judge 1.5 "$(date -Iseconds)"
  run "$RUN" --agent judge --explain -p x
  assert_success
  assert_output --partial 'budget:      judge: $0.5 a call, $1.5 of $10 today, 1 of 3 calls this hour'
}

@test "a hand run has no budget and no cap (negative control)" {
  spent '' 99 "$(date -Iseconds)"
  run "$RUN" --role watcher -p x
  assert_success
  refute grep -qx -- --max-budget-usd "$SANDBOX/claude.argv"
  run "$RUN" --role watcher --explain -p x
  assert_output --partial 'budget:      none (a hand run)'
}

@test "the first stop of the day pages once at high priority, naming the raise; a second stop does not page" {
  spent judge 11 "$(date -Iseconds)"
  run "$RUN" --agent judge -p x
  assert_failure 75
  assert_output --partial 'To go on today: agentctl budget judge raise <usd>'
  run "$RUN" --agent judge -p x
  assert_failure 75
  run grep -c '^agent-notify .*-p high .*-k decision .*judge stopped at its budget' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "a raise lifts today's caps, and adds to an earlier raise" {
  CTL="$REPO_ROOT/.local/bin/agentctl"
  spent judge 11 "$(date -Iseconds)"
  run "$CTL" budget judge raise 1
  assert_success
  run "$RUN" --agent judge -p x
  assert_failure 75
  run "$CTL" budget judge raise 2.5 1
  assert_output --partial '$11 of $13.5'
  run "$RUN" --agent judge -p x
  assert_success
  assert_output OK
}

@test "yesterday's raise does not lift today's cap" {
  spent judge 11 "$(date -Iseconds)"
  mkdir -p "$HOME/.local/state/agentctl/judge"
  printf '%s 50 0\n' "$(date +%F -d yesterday)" > "$HOME/.local/state/agentctl/judge/budget-raise"
  run "$RUN" --agent judge -p x
  assert_failure 75
}

@test "agentctl budget lists spend against each budgeted name, and refuses a bad raise" {
  CTL="$REPO_ROOT/.local/bin/agentctl"
  spent judge 1.5 "$(date -Iseconds)"
  run "$CTL" budget
  assert_success
  assert_line --regexp '^judge +\$0.5 +\$1.5 of \$10 +1 of 3$'
  run "$CTL" budget judge raise lots
  assert_failure
  run "$CTL" budget nobody raise 1
  assert_failure
}
