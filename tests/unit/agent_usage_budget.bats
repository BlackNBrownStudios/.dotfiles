#!/usr/bin/env bats
# agent-usage budget: one line per ledger bill, each read from the system that bills it; a bill that
# cannot be read or priced is named and left out of the total, never counted as $0. Every reader is a stub.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/prom_lib_curl'
  sandbox_init basic
  export AU="$REPO_ROOT/.local/bin/agent-usage"
  export BUDGET_LEDGER="$HOME/budget" TOKENS_DIR="$HOME/token-usage" CLAUDE_ACCT_CONFIG="$HOME/accounts"
  export PROM_LIB="$HOME/prom-stub.sh" FIX="$HOME/fix" BUDGET_JSON="$HOME/budget.json" PROJECT_MAP="$HOME/project-map.json"
  export BUDGET_NOW="2026-11-11T00:00:00-08:00"   # day 10 done: a third of a 30-day month
  mkdir -p "$TOKENS_DIR" "$FIX" "$HOME/bin"
  export PATH="$HOME/bin:$PATH"
  printf 'main -\nbnb ~/.claude-bnb\n' > "$CLAUDE_ACCT_CONFIG"
  cat > "$BUDGET_LEDGER" <<'EOF'
# a comment line, and a trailing one below
main   subscription 100 ref=main   # fee
bnb    subscription 200 ref=bnb
codex  subscription 20  ref=codex
lazer  litellm      -
gh     github       -   ref=Org
do     digitalocean -
EOF
  echo '{"trackers":{"playground":{"names":["engine"]}}}' > "$PROJECT_MAP"
  for d in 01 02 03 04 05 06 07 08 09 10; do
    echo '{"fleet_cost":{"by_account":{"claude":{"usd":10},"claude-bnb":{"usd":30}},"other_harness":{"codex":{"usd":2}}}}' > "$TOKENS_DIR/2026-11-$d.json"
  done
  lazer 20 250 1796083200 60   # spend, budget, reset (2026-12-01), claude-acct textfile age
  echo '{"budgets":[{"budget_product_sku":"actions","budget_amount":220},{"budget_product_sku":"packages","budget_amount":0}]}' > "$FIX/gh-budgets"
  echo '{"usageItems":[{"product":"actions","netAmount":30},{"product":"git_lfs","netAmount":3}]}' > "$FIX/gh-usage"
  echo '{"month_to_date_usage":"50.00"}' > "$FIX/do"
  # the body is this test's own code and names its fixture dir by $HOME/fix
  gh_script <<'EOF'
case "$*" in
  *budgets*) cat "$HOME/fix/gh-budgets" ;;
  *"usage?year=2026&month=11"*) cat "$HOME/fix/gh-usage" ;;
  *) exit 1 ;;
esac
EOF
  cat > "$HOME/bin/doctl" <<'EOF'
#!/usr/bin/env bash
cat "$FIX/do"
EOF
  cat > "$PROM_LIB" <<'EOF'
prom_q() {
  local f; case "$1" in *claude_account_*) f=$FIX/lazer ;; *) return 1 ;; esac
  [ -s "$f" ] || return 1; printf '{"status":"success","data":{"result":%s}}' "$(cat "$f")"
}
EOF
  prom_lib_curl   # the native reader's curl answers from prom_q above
  chmod +x "$HOME/bin/"*
}

# lazer <spend> <budget> <reset epoch> <textfile age>: the series claude-acct publishes for the team
lazer() {
  printf '[{"metric":{"__name__":"claude_account_usd_used","account":"lazer"},"value":[0,"%s"]},{"metric":{"__name__":"claude_account_usd_budget","account":"lazer"},"value":[0,"%s"]},{"metric":{"__name__":"claude_account_resets_timestamp_seconds","account":"lazer"},"value":[0,"%s"]},{"metric":{"__name__":"claude_account_textfile_age_seconds"},"value":[0,"%s"]}]' "$@" > "$FIX/lazer"
}

b() { "$AU" budget --json | jq -c "$1 | walk(if type == \"number\" then . + 0 else . end)"; }

@test "every bill is read from its own system, and the totals are the sum of the lines" {
  run b '[.lines[] | [.name, .cap, .spent, .projected, .status]]'
  assert_success
  assert_output '[["main",100,100,100,"ok"],["bnb",200,200,200,"ok"],["codex",20,20,20,"ok"],["lazer",250,20,60,"ok"],["gh",220,33,99,"ok"],["do",null,50,150,"ok"]]'
  run b '[.total.spent, .total.projected, .total.caps, .partial]'
  assert_output '[423,629,790,[]]'
}

@test "a subscription carries its account's list-price work from the month's finished days, a dot dir included, a bad snapshot skipped" {
  rm "$TOKENS_DIR/2026-11-04.json"
  echo 'not json' > "$TOKENS_DIR/2026-11-05.json"
  echo '[1]' > "$TOKENS_DIR/2026-11-06.json"
  echo '{"fleet_cost":{"by_account":{"claude":{"usd":99}}}}' > "$TOKENS_DIR/2026-11-11.json"   # today: not done yet
  run b '[(.lines[] | select(.kind == "subscription") | .list_usd), .list_days, .total.list_usd]'
  assert_success
  assert_output '[70,210,14,{"covered":7,"due":10,"split":0},294]'
}

@test "an unread bill is named and left out of the total, never \$0 (negative control)" {
  : > "$FIX/lazer"
  run b '[(.lines[] | select(.name == "lazer") | [.status, .spent]), .partial, .total.spent]'
  assert_success
  assert_output '[["unread",null],["lazer"],403]'
  run "$AU" budget
  assert_success
  assert_output --partial 'partial, not counted: lazer'
}

@test "a bill with no known price is unpriced, and a pool past its cap is over and ends the month at its spend" {
  sed -i 's/^codex  subscription 20 /codex  subscription ? /' "$BUDGET_LEDGER"
  lazer 228 50 1795132800 60
  run b '[(.lines[] | select(.name == "codex" or .name == "lazer") | [.status, .spent, .projected]), .partial]'
  assert_success
  assert_output '[["unpriced",null,null],["over",228,228],["codex"]]'
  # an unknown fee still carries the plan's list-price work
  run b '.lines[] | select(.name == "codex") | .list_usd'
  assert_output '20'
  run b '.lines[] | select(.name == "lazer") | .note'
  assert_output '"past its $50 cap; its budget window resets 2026-11-20, not on the 1st"'
}

@test "a ledger line of an unknown kind, a bad price or a copied cap is refused with its line number" {
  echo 'x cloud 5' >> "$BUDGET_LEDGER"
  run "$AU" budget
  assert_failure
  assert_output --partial ':8: want `name kind usd_month'
  sed -i '$d' "$BUDGET_LEDGER"; echo 'x digitalocean five' >> "$BUDGET_LEDGER"
  run "$AU" budget
  assert_failure
  assert_output --partial "usd_month 'five' is not a number"
  for v in 40 '?'; do
    sed -i '$d' "$BUDGET_LEDGER"; echo "x digitalocean $v" >> "$BUDGET_LEDGER"
    run "$AU" budget
    assert_failure
    assert_output --partial "a digitalocean bill's cap comes from its system"
  done
}

@test "a stale claude-acct textfile makes the pool unread, not a frozen number" {
  lazer 20 250 1796083200 7200
  run b '.lines[] | select(.name == "lazer") | [.status, .note]'
  assert_success
  assert_output "[\"unread\",\"claude-acct's textfile is 2.0h old (timer claude-acct-usage)\"]"
}

@test "the split puts each fee on its account's projects and lanes, metered cash on its ledger project, and sums to the total" {
  for d in 01 02 03 04 05 06 07 08 09 10; do
    echo '{"fleet_cost":{"by_account":{"claude":{"usd":10},"claude-bnb":{"usd":30}},"by_session":[
      {"usd":6,"account":"claude","project":"dotfiles","origin":"queue"},
      {"usd":4,"account":"claude","project":"_unscoped","origin":"hand"},
      {"usd":30,"account":"claude-bnb","project":"playground","origin":"runner"},
      {"usd":2,"harness":"codex","project":"trader","origin":"run"}]}}' > "$TOKENS_DIR/2026-11-$d.json"
  done
  echo '{"usageItems":[{"product":"actions","netAmount":30,"repositoryName":"engine"},{"product":"git_lfs","netAmount":3}]}' > "$FIX/gh-usage"
  run b '[.by_project, .by_lane, .total.spent]'
  assert_success
  # main 100: dotfiles 60, unattributed 40; bnb 200 + gh engine 30 -> playground; codex 20 -> trader; gh 3 + do 50 + lazer 20 -> unattributed
  assert_output '[[{"name":"playground","usd":230},{"name":"unattributed","usd":113},{"name":"dotfiles","usd":60},{"name":"trader","usd":20}],[{"name":"runner","usd":200},{"name":"queue","usd":60},{"name":"digitalocean","usd":50},{"name":"hand","usd":40},{"name":"github","usd":33},{"name":"run","usd":20},{"name":"litellm","usd":20}],423]'
}

@test "a bill paid_by someone else is shown and left out of our total, the split and check" {
  sed -i 's/^lazer  litellm      -/lazer  litellm      -  paid_by=lazer/' "$BUDGET_LEDGER"
  lazer 228 50 1796083200 60
  run b '[(.lines[] | select(.name == "lazer") | [.status, .spent, .paid_by]), .total.spent, .total.caps, .others_pay, ([.by_project[].usd] | add)]'
  assert_success
  assert_output '[["over",228,"lazer"],403,540,[{"name":"lazer","paid_by":"lazer","spent":228}],403]'
  "$AU" budget --json > "$BUDGET_JSON"
  run "$AU" budget check
  assert_success
  assert_output 'budget on pace'
  run "$AU" budget
  assert_output --partial 'lazer is paid by lazer: shown, not in our total'
}

@test "check trips on a product over pace, a stale file and a reader unread for a day" {
  echo '{"usageItems":[{"product":"actions","netAmount":100}]}' > "$FIX/gh-usage"   # 220 * 1/3 + 15 = 88
  "$AU" budget --json > "$BUDGET_JSON"
  run "$AU" budget check
  assert_failure
  assert_output 'gh actions $100 is ahead of pace: past $88 of its $220 cap on day 11'
  # the file carries the same reasons as `needs`, which the Costs Budget tab shows
  run jq -r '.needs[]' "$BUDGET_JSON"
  assert_output 'gh actions $100 is ahead of pace: past $88 of its $220 cap on day 11'
  BUDGET_NOW="2026-11-11T03:00:00-08:00" run "$AU" budget check
  assert_failure
  assert_output 'budget.json is 3.0h old (the fleet-budget runner, on the tools lease holder)'
  # the do reader fails: not a trip until it has failed for a day, its first failure carried from file to file
  : > "$FIX/do"; echo '{"usageItems":[]}' > "$FIX/gh-usage"
  "$AU" budget --json > "$BUDGET_JSON.new" && mv "$BUDGET_JSON.new" "$BUDGET_JSON"
  run "$AU" budget check
  assert_success
  BUDGET_NOW="2026-11-12T01:00:00-08:00" "$AU" budget --json > "$BUDGET_JSON.new" && mv "$BUDGET_JSON.new" "$BUDGET_JSON"
  run jq -r '.lines[] | select(.name == "do") | .unread_since' "$BUDGET_JSON"
  assert_output '2026-11-11T00:00:00-08:00'
  BUDGET_NOW="2026-11-12T01:00:00-08:00" run "$AU" budget check
  assert_failure
  assert_output --partial 'do unread since 2026-11-11T00:00'
}

@test "--write keeps the budget in the synced store budget, where check reads it on any machine, and carries unread_since" {
  # The red this guards: the file was per machine (~/.local/state/fleet), written on the fleet lease
  # holder, which has no aws or doctl, and read by the watch on the tools lease holder (2026-12-05).
  unset BUDGET_JSON
  local f="$HOME/.agent/budget/budget.json"
  run "$AU" budget --write
  assert_success
  assert_output "wrote $f: 0 needs"
  run jq -r '[.schema, .total.spent + 0] | @tsv' "$f"
  assert_output "$(printf '2\t423')"
  run ls -A "$HOME/.agent/budget"
  assert_output budget.json   # the temp file was renamed over, never left for a store sync to commit
  [ ! -e "$HOME/.local/state/fleet/budget.json" ]
  run "$AU" budget check
  assert_success
  assert_output 'budget on pace'
  # a failed reader's first failure is carried from the store copy into the next write
  : > "$FIX/do"
  "$AU" budget --write
  BUDGET_NOW="2026-11-12T01:00:00-08:00" "$AU" budget --write
  run jq -r '.lines[] | select(.name == "do") | .unread_since' "$f"
  assert_output '2026-11-11T00:00:00-08:00'
  # negative control: check refuses --write, and a missing ledger writes nothing
  run "$AU" budget check --write
  assert_failure
  rm "$BUDGET_LEDGER" "$f"
  run "$AU" budget --write
  assert_failure
  [ ! -e "$f" ]
}

@test "--write under agentctl declares the runner's outcome: WORKED on a write, FAILED when nothing was written" {
  # agentctl promotes a run that wrote no last-outcome to STALLED, which latches fleet-liveness red.
  unset BUDGET_JSON
  export AGENTCTL_NAME=fleet-budget AGENTCTL_STATE_DIR="$HOME/agentctl-state"
  local o="$AGENTCTL_STATE_DIR/fleet-budget/last-outcome"
  # the verdict the runner left, "none" when it left none (the bug: agentctl then reads STALLED)
  verdict() { cat "$o" 2>/dev/null || echo none; }
  last_activity() { tail -n 1 "${o%/*}/activity.log" 2>/dev/null || echo none; }
  run "$AU" budget --write
  assert_success
  assert_output "wrote $HOME/.agent/budget/budget.json: 0 needs"
  run verdict
  assert_output WORKED
  run "$AU" budget --write --json
  assert_success
  run verdict
  assert_output WORKED
  run last_activity
  assert_output --partial 'outcome=WORKED wrote budget.json'   # one short line, never the JSON document
  refute_output --partial '"lines"'
  # negative controls: a read, a check and an abbreviated flag declare nothing
  rm "$o"
  run "$AU" budget --json
  run "$AU" budget check --write
  assert_failure
  run "$AU" budget --wri
  assert_failure
  [ ! -e "$o" ]
  # a failed write is FAILED with the reason the verb gave
  rm "$BUDGET_LEDGER"
  run "$AU" budget --write
  assert_failure
  run verdict
  assert_output FAILED
  run last_activity
  assert_output --partial "why: agent-usage budget: no ledger at $BUDGET_LEDGER"
}

# aws_budget <type> <time unit> <limit> <actual> [forecast] [currency]: describe-budget's answer
aws_budget() {
  local u="${6:-USD}" fc=""
  [ -n "${5:-}" ] && fc=",\"ForecastedSpend\":{\"Amount\":\"$5\",\"Unit\":\"$u\"}"
  printf '{"Budget":{"BudgetType":"%s","TimeUnit":"%s","BudgetLimit":{"Amount":"%s","Unit":"%s"},"CalculatedSpend":{"ActualSpend":{"Amount":"%s","Unit":"%s"}%s}}}' \
    "$1" "$2" "$3" "$u" "$4" "$u" "$fc"
}

@test "aws reads the budget its line names from AWS Budgets in one call, AWS's forecast the projection" {
  echo 'aws    aws          -   ref=prof account=111122223333 budget=ci-month project=playground lane=ci' >> "$BUDGET_LEDGER"
  cat > "$HOME/bin/aws" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$FIX/aws-calls"
[ "$1 $2" = "budgets describe-budget" ] || exit 2
[ -s "$FIX/aws" ] || { echo 'Error when retrieving credentials from custom-process' >&2; exit 255; }
cat "$FIX/aws"
EOF
  chmod +x "$HOME/bin/aws"
  aws_budget COST MONTHLY 600 100 650 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .cap, .spent, .projected, .note]'
  assert_success
  assert_output '["ok",600,100,650,"projected by AWS'"'"'s forecast"]'
  run cat "$FIX/aws-calls"
  assert_output 'budgets describe-budget --account-id 111122223333 --budget-name ci-month --profile prof --output json'
  "$AU" budget --json > "$BUDGET_JSON"
  run "$AU" budget check
  assert_failure
  assert_output 'aws projects to $650 this month, past its $600 cap'
  # a forecast below what is spent, or none, is no forecast: the line paces itself
  aws_budget COST MONTHLY 600 100 40 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .projected, .note]'
  assert_output '["ok",300,""]'
  aws_budget COST MONTHLY 600 100 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .projected]'
  assert_output '["ok",300]'
  # past the cap is over, whatever the forecast
  aws_budget COST MONTHLY 900 1011 1105 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .note]'
  assert_output '["over","past its $900 cap; projected by AWS'"'"'s forecast"]'
  # not monthly, not cost, not USD, no spend block, or a failed credential: unread, never $0
  aws_budget COST ANNUALLY 9000 100 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .spent, .note]'
  assert_output '["unread",null,"aws budget ci-month is not a monthly cost budget"]'
  aws_budget USAGE MONTHLY 10 1 > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | .note'
  assert_output '"aws budget ci-month is not a monthly cost budget"'
  aws_budget COST MONTHLY 600 100 650 EUR > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | .note'
  assert_output '"aws budget ci-month is not in USD"'
  echo '{"Budget":{"BudgetType":"COST","TimeUnit":"MONTHLY","BudgetLimit":{"Amount":"600","Unit":"USD"}}}' > "$FIX/aws"
  run b '.lines[] | select(.name == "aws") | [.status, .note]'
  assert_output '["unread","unexpected answer: '"'"'CalculatedSpend'"'"'"]'
  : > "$FIX/aws"
  run b '[(.lines[] | select(.name == "aws") | [.status, .note]), .partial]'
  assert_output '[["unread","aws failed: Error when retrieving credentials from custom-process"],["aws"]]'
  # a line that does not name its budget is unread, with no call made
  sed -i 's/ account=111122223333 budget=ci-month//' "$BUDGET_LEDGER"; : > "$FIX/aws-calls"
  run b '.lines[] | select(.name == "aws") | [.status, .note]'
  assert_output '["unread","an aws line names its account= and budget="]'
  run cat "$FIX/aws-calls"
  assert_output ''
}

@test "check with no budget file says so and exits 1" {
  run "$AU" budget check
  assert_failure
  assert_output --partial "no readable $BUDGET_JSON"
}

@test "review fixes: a missing claude-acct age is unread, a dot repo joins its project, a bad ref is refused, an old file is a schema error" {
  printf '[{"metric":{"__name__":"claude_account_usd_used","account":"lazer"},"value":[0,"20"]}]' > "$FIX/lazer"
  run b '.lines[] | select(.name == "lazer") | .status'
  assert_output '"unread"'
  lazer 20 250 1796083200 60
  echo '{"usageItems":[{"product":"Actions","netAmount":30,"repositoryName":".dotfiles"}]}' > "$FIX/gh-usage"
  run b '[(.by_project[] | select(.name == "dotfiles") | .usd), (.lines[] | select(.name == "gh") | .products.actions.spent)]'
  assert_output '[30,30]'
  echo 'x digitalocean - ref=a"b' >> "$BUDGET_LEDGER"
  run "$AU" budget
  assert_failure
  assert_output --partial "letters, digits, _ . - only"
  sed -i '$d' "$BUDGET_LEDGER"
  echo '{"schema":1,"lines":[]}' > "$BUDGET_JSON"
  run "$AU" budget check
  assert_failure
  assert_output --partial "is not schema 2"
  run "$AU" budget check --json
  assert_failure
}


# renews <now> <day>: the date main's line gives for that charge day
renews() {
  sed -i -E "s/^main .*/main subscription 100 ref=main renews=$2/" "$BUDGET_LEDGER"
  BUDGET_NOW="$1T12:00:00-08:00" "$AU" budget --json | jq -r '.lines[] | select(.name == "main") | .renews_on'
}

@test "renews= gives the next charge date: this month, today, next month, over the year end, and a short month's last day" {
  local now day want
  while read -r now day want; do
    run renews "$now" "$day"
    assert_success
    assert_output "$want"
  done <<'EOF'
2026-11-11 26 2026-11-26
2026-11-11 11 2026-11-11
2026-11-11 3 2026-12-03
2026-12-26 6 2027-01-06
2026-11-11 31 2026-11-30
2027-01-31 30 2027-02-28
EOF
}

@test "the renews column shows the date, and ? only for a fee of ours with no charge day" {
  sed -i 's/^main .*/main subscription 100 ref=main renews=26/' "$BUDGET_LEDGER"
  printf 'free subscription 0\nfam subscription 20 paid_by=family\n' >> "$BUDGET_LEDGER"
  run "$AU" budget
  assert_success
  assert_line --regexp '^  main .* 2026-11-26  '
  assert_line --regexp '^  bnb .* \?  '
  refute_line --regexp '^  (free|fam|do|lazer) .*\?'
}

@test "a renews= that is no day of the month, or on a metered bill, is refused with its line number" {
  local bad
  for bad in 'x subscription 5 renews=0' 'x subscription 5 renews=32' 'x subscription 5 renews=2026-12-26' 'x litellm - renews=3'; do
    echo "$bad" > "$BUDGET_LEDGER"
    run "$AU" budget
    assert_failure
    assert_output --partial "budget:1: renews="
  done
}
