#!/usr/bin/env bats
# judge-eval: every judge lane scored against its ground truth (~/.local/src/docs/judges.md).
# The fixture is written as files, never by running a judge: asks under $HOME/.agent/asks,
# calls.jsonl, dispatch's verdicts.jsonl, a canned agent-queue list and a canned notes ingest record.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  JUDGE_EVAL="$REPO_ROOT/.local/bin/judge-eval"
  export AGENTCTL_CONF_DIR="$HOME/conf" AGENTCTL_CALLS="$HOME/calls.jsonl" FLEET_DISPATCH_DIR="$HOME/dispatch"
  # The findings record: empty unless review_fixture writes one, so no review lane by default.
  export REVIEW_FINDINGS="$HOME/findings.jsonl"
  unset AGENT_ASK_DELAY_RULES
  mkdir -p "$AGENTCTL_CONF_DIR" "$FLEET_DISPATCH_DIR" "$HOME/.agent/asks/demo"
  echo 'ask policy v2' > "$HOME/ask-policy.md"; echo 'dispatch policy v1' > "$HOME/dispatch-policy.md"
  printf 'PROMPT="%s"\nDELAY_RULES=fast@repo=0\nSCORE=ask-answers\n' "$HOME/ask-policy.md" > "$AGENTCTL_CONF_DIR/ask-judge.conf"
  printf 'PROMPT="%s"\nSCORE=dispatch-queue\n' "$HOME/dispatch-policy.md" > "$AGENTCTL_CONF_DIR/dispatch-judge.conf"
  echo 'SCORE=sweep-untouched' > "$AGENTCTL_CONF_DIR/ask-sweep.conf"
  echo 'SCORE=triage-untouched' > "$AGENTCTL_CONF_DIR/inbox-triage.conf"
  echo 'SCORE=plan-dispatched' > "$AGENTCTL_CONF_DIR/inbox-plan.conf"
  echo 'EFFECT=acts' > "$AGENTCTL_CONF_DIR/shepherd.conf"
  NOW_ISO="$(date +%Y-%m-%dT%H:%M:%S%z)"
  local ask_sha dispatch_sha
  ask_sha="$(git hash-object "$HOME/ask-policy.md")"; dispatch_sha="$(git hash-object "$HOME/dispatch-policy.md")"
  {
    call c1 ask-judge "$ask_sha" 1000 0.12
    call c0 ask-judge "an-older-prompt" 3000 0.5
    call d1 dispatch-judge "$dispatch_sha" 20000 0.6
  } > "$AGENTCTL_CALLS"
  # agent-queue list --json --state all, canned
  export JUDGE_EVAL_QUEUE_CMD=queue-stub QUEUE="$HOME/queue.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$QUEUE" > "$SANDBOX/bin/queue-stub"
  chmod +x "$SANDBOX/bin/queue-stub"
  : > "$QUEUE"
  # notes log --json --days 7, canned
  export JUDGE_EVAL_INGEST_CMD=ingest-stub INGEST="$HOME/ingest.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$INGEST" > "$SANDBOX/bin/ingest-stub"
  chmod +x "$SANDBOX/bin/ingest-stub"
  : > "$INGEST"
}

# ago <date -d offset>: that time as the chain event log writes it
ago() { date -d "$1" +%Y-%m-%dT%H:%M:%S.123456789%:z; }

# ev <action> <id> <at> [key=value]...: one chain event log line, by the triager unless a pair says
ev() {
  local a="$1" id="$2" at="$3" kv; shift 3
  { printf '{"action":"%s","id":"%s","ts":"%s","from":"demo","by":"","text":"row %s"}' "$a" "$id" "$at" "$id"
    for kv in "$@"; do jq -cn --arg k "${kv%%=*}" --arg v "${kv#*=}" '{($k): $v}'; done; } | jq -sc add
}

# call <id> <agent> <prompt sha> <ms> <cost>: one calls.jsonl line
call() {
  jq -cn --arg i "$1" --arg a "$2" --arg s "$3" --argjson ms "$4" --argjson c "$5" --arg at "$NOW_ISO" \
    '{id: $i, agent: $a, at: $at, duration_ms: $ms, exit: 0, is_error: false, prompt_sha: $s, cost_usd: $c}'
}

# ask <id> <key=value>...: one ask file, judged now by call c1 unless a pair says otherwise
ask() {
  local id="$1" kv; shift
  # agent-ask keeps a key's first value, so the pairs go before the defaults they override
  {
    printf 'id: %s\nproject: demo\nquestion: %s?\n' "$id" "$id"
    for kv in "$@"; do printf '%s: %s\n' "${kv%%=*}" "${kv#*=}"; done
    printf 'options: yes|no\nrecommend: yes\nstatus: answered\nanswered_by: human\n'
    printf 'judge_type: agent_policy\njudge_rule: agent_policy\njudge_call: c1\njudged_at: %s\nanswered_at: %s\n' "$NOW_ISO" "$NOW_ISO"
  } > "$HOME/.agent/asks/demo/$id.md"
}

ask_fixture() {
  ask tp1 judge=take-recommend answer=Yes
  ask fp1 judge=answer:left options= answer=right
  ask fn1 judge=human answer=yes
  ask tn1 judge=human answer=no
  ask tn2 judge=human 'answer=in session: ok, no then'
  ask unsc judge=take-recommend 'answer=in session: sure thing'
  ask gate judge=human judge_rule=gate judge_call= answer=yes
  ask err1 judge=error judge_rule= answer=yes
  ask old1 judge=take-recommend judge_call=c0 answer=yes
  ask live_over judge=take-recommend judge_rule=fast answered_by=judge judge_override=no answer=yes
  ask live_none judge=take-recommend judge_rule=fast answered_by=judge judge_override=none answer=yes
  ask live_kept judge=take-recommend judge_rule=fast answered_by=judge judge_override=kept answer=yes
  ask live_wait judge=take-recommend judge_rule=fast answered_by=judge answer=yes
  ask pend judge=human status=pending answer=
  ask unclear judge=human judge_rule=unclear-ask answer=yes
}

@test "ask-judge: the confusion matrix against the human, live reviews, in-session picks, gates and unclear asks" {
  ask_fixture
  run "$JUDGE_EVAL" ask-judge --json
  assert_success
  run jq -c '.agents[0].total | [.verdicts, .errors, .tp, .fp, .fn, .tn, .pending, .unscorable, .coverage, .precision, .false_defer_pct, .kappa]' <<<"$output"
  # tp: tp1, live_kept; fp: fp1, live_over; fn: fn1; tn: tn1, tn2 (the session text names "no");
  # pending: live_wait, pend; unscorable: unsc (free text), unclear (the asker's fault) and
  # live_none (a message naming no option is silence, never agreement); gate and old1 (another
  # prompt) are out
  assert_output '[13,1,2,2,1,2,2,3,58.3,50,33.3,0.16]'
  run "$JUDGE_EVAL" ask-judge --json
  run jq -c '.agents[0].total | [.unscorable_pct, .unscorable_by]' <<<"$output"
  assert_output '[25,{"answer naming no option":1,"live answer not reviewed":1,"unclear ask":1}]'
  run "$JUDGE_EVAL" ask-judge
  assert_line '  unscorable 3 of 12 (25%): 1 answer naming no option, 1 live answer not reviewed, 1 unclear ask'
}

@test "ask-judge: an answer with a note is scored by the option it leads with, free text by none" {
  ask n_fn judge=human options='a|b' recommend=a 'answer=a (human 2026-11-06: keep moving)'
  ask n_tn judge=human options='a|b' recommend=a 'answer=b: go with the other one'
  ask n_tp judge=take-recommend options='a|b' recommend=a 'answer=in session: go with a'
  ask n_ex judge=take-recommend options='ship it!|wait' 'recommend=ship it!' 'answer=Ship it!'
  # negative controls: the article "a" names no option, two options name none, and free text to
  # an ask with options is never compared as text (main read each as a disagreement)
  ask n_art judge=human options='a|b' recommend=a 'answer=A new problem first: a broken thing'
  ask n_two judge=human options='a|b' recommend=a 'answer=a or b, whichever'
  ask n_txt judge=human options='a|b' recommend=a 'answer=whatever you recommend'
  ask n_cxl judge=human options='a|b' recommend=a status=cancelled answer=
  run "$JUDGE_EVAL" ask-judge --json
  assert_success
  run jq -c '.agents[0].total | [.tp, .fn, .tn, .unscorable, .unscorable_by]' <<<"$output"
  assert_output '[2,1,1,4,{"answer naming no option":3,"cancelled unanswered":1}]'
}

@test "ask-judge: a deferral of a hard-stop type or rule, or of no type, is no false-defer; one of a type that can go live is" {
  ask hs_fn judge=human judge_type=product_taste answer=yes
  ask hs_tn judge=human judge_type=human_physical_action answer=no
  ask hs_ans judge=take-recommend judge_type=product_taste answer=yes
  # a human criterion decided it: the policy sends the ask to the human whatever its type
  ask crit_fn judge=human judge_type=ship_deploy judge_rule=external answer=yes
  ask crit_tn judge=human judge_type=agent_policy judge_rule=knowledge answer=no
  # the judge before 2026-11-06 recorded no type, so the hard-stop check cannot be made
  ask old_fn judge=human judge_type= judge_rule= answer=yes
  # a hard-stop rule names the cause even with no type: a gate the judge saw
  ask gate_c1 judge=human judge_type= judge_rule=gate answer=yes
  ask live_fn judge=human judge_type=engineering_design answer=yes
  ask live_tn judge=human judge_type=agent_policy answer=no
  run "$JUDGE_EVAL" ask-judge --json
  assert_success
  # hs_fn, hs_tn, crit_fn, crit_tn and gate_c1 are hard stops, old_fn untyped; hs_ans still scores the judge's own answer
  run jq -c '.agents[0].total | [.tp, .fn, .tn, .unscorable, .false_defer_pct, .unscorable_by]' <<<"$output"
  assert_output '[1,1,1,6,50,{"hard stop":5,"untyped deferral":1}]'
}

@test "ask-judge: an answer assumed after its wait is counted, and an override on it is an fp" {
  ask_fixture
  ask as_over judge=take-recommend judge_rule=fast answered_by=judge assume_at=2026-11-06T10:00:00-0800 judge_override=no answer=yes
  ask as_ok judge=take-recommend judge_rule=fast answered_by=judge assume_at=2026-11-06T10:00:00-0800 judge_override=none answer=yes
  # a human answer inside the wait is the human's, never an assumed one
  ask as_human judge=take-recommend judge_rule=fast assume_at=2026-11-06T10:00:00-0800 assume_answer=yes answer=no
  run "$JUDGE_EVAL" ask-judge --json
  assert_success
  run jq -c '.agents[0].total | [.assumed, .assumed_overridden]' <<<"$output"
  assert_output '[2,1]'
  run "$JUDGE_EVAL" ask-judge
  assert_line '  assumed 2, 1 overridden'
}

@test "ask-judge: precision carries its 95% Wilson interval, and each rule its live flag" {
  ask_fixture
  run "$JUDGE_EVAL" ask-judge --json
  run jq -c '.agents[0] | [.total.precision_lo, .total.precision_hi, .live,
    (.rules[] | select(.rule == "agent_policy") | [.live, has("bar")]),
    (.rules[] | select(.rule == "fast") | .live), (.misses | map(.id) | sort)]' <<<"$output"
  assert_output '[15,85,["fast@self","fast@repo"],[false,false],true,["fp1","live_over"]]'
  run "$JUDGE_EVAL" ask-judge
  assert_success
  assert_line --regexp '^  agent_policy .* shadow$'
  assert_line --regexp '^  fast .* live$'
  assert_line --partial 'calls 1, 0 failed'
}

@test "--any-prompt also counts verdicts under an older prompt; the default is the current prompt only" {
  ask_fixture
  run "$JUDGE_EVAL" ask-judge --any-prompt --json
  run jq -c '[.scope.prompt, .agents[0].total.tp, .agents[0].calls.n]' <<<"$output"
  assert_output '["any",3,2]'
  echo 'ask policy v3' > "$HOME/ask-policy.md"
  run "$JUDGE_EVAL" ask-judge
  assert_success
  assert_line '  no verdicts in scope'
}

@test "dispatch-judge: the newest verdict per row against its queue item; a failed line or failed item is wrong" {
  local at; at="$(date -Iseconds)"
  v() { jq -cn --arg v "$1" --arg k "$2" --arg at "${3:-$at}" '{verdict: $v, project: "p", key: $k, at: $at, rule: "fits", judge_call: "d1"}'; }
  {
    v skip 'row two' 2026-01-01T00:00:00-08:00
    v dispatch 'row one'; v dispatch 'row two'; v dispatch 'row three'; v dispatch 'row four'
    v skip 'row five'; v error 'row six'
    jq -cn --arg at "$(date -d '+1 min' -Iseconds)" '{verdict: "failed", project: "p", key: "row three", at: $at}'
  } > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  {
    echo '{"from":"board:p:row one","state":"done","status":"ok"}'
    echo '{"from":"board:p:row two","state":"done","status":"failed"}'
    echo '{"from":"board:p:row four","state":"running","status":""}'
    echo '{"from":"intake:x","state":"done","status":"ok"}'
  } > "$QUEUE"
  run "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  run jq -c '.agents[0] | [.total | .verdicts, .errors, .tp, .fp, .pending, .unscorable, .cost_per_verdict],
    (.misses | map([.id, .answer]) | sort)' <<<"$output"
  # row five's skip is recent and nothing started it: pending, not yet a right defer
  assert_line '[6,1,1,2,2,0,0.1]'
  assert_line '[["row three","failed"],["row two","done/failed"]]'
}

@test "dispatch-judge: a shaping item queued before the verdict does not label it; the work item queued after does" {
  local at; at="$(date -Iseconds)"
  v() { jq -cn --arg k "$1" --arg at "$at" '{verdict: "dispatch", project: "p", key: $k, at: $at, rule: "fits", judge_call: "d1"}'; }
  q() { jq -cn --arg k "$1" --arg t "$2" --arg q "$3" --arg st "$4" '{from: "board:p:\($k)", state: "done", status: $st, tags: $t, queued: $q}'; }
  local before after; before="$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)"; after="$(date -u -d '+1 min' +%Y-%m-%dT%H:%M:%SZ)"
  { v 'row one'; v 'row two'; v 'row three'; v 'row four'; v 'row five'; } > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  {
    # the list order is the queue's, not the time order: the shaping item is last, as in the live queue
    q 'row one' 'tier2 requested' "$after" ok; q 'row one' 'shaping requested' "$before" cancelled
    q 'row two' 'tier2 requested' "$after" cancelled; q 'row two' 'shaping requested' "$before" cancelled
    # only a shaping item, before or after the verdict: it never ran the work, so the verdict is pending
    q 'row three' 'shaping requested' "$before" cancelled
    q 'row five' 'shaping requested' "$after" cancelled
    # a work item queued before the verdict and a shaping item last: the work item labels it, not the shaping one
    q 'row four' 'tier2 requested' "$before" ok; q 'row four' 'shaping requested' "$after" cancelled
  } > "$QUEUE"
  run "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  run jq -c '.agents[0] | [.total | .tp, .fp], (.misses | map([.id, .answer]) | sort)' <<<"$output"
  assert_line '[2,1]'
  assert_line '[["row two","done/cancelled"]]'
}

@test "dispatch-judge: an unrated end is not wrong; a failed line is, though a later cleared restarted its count" {
  local at; at="$(date -Iseconds)"
  v() { jq -cn --arg v "$1" --arg k "$2" --arg at "${3:-$at}" '{verdict: $v, project: "p", key: $k, at: $at, rule: "fits", judge_call: "d1"}'; }
  {
    v dispatch 'row one'; v dispatch 'row two'; v dispatch 'row three'; v dispatch 'row four'
    v failed 'row two' "$(date -d '+1 min' -Iseconds)"; v cleared 'row two' "$(date -d '+2 min' -Iseconds)"
  } > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  {
    echo '{"from":"board:p:row one","state":"done","status":"failed","end_reason":"limit"}'
    echo '{"from":"board:p:row two","state":"queued","status":""}'
    echo '{"from":"board:p:row three","state":"done","status":"failed","end_reason":"timeout"}'
    echo '{"from":"board:p:row four","state":"done","status":"ok","end_reason":"cut"}'
  } > "$QUEUE"
  run "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  run jq -c '.agents[0] | [.total | .tp, .fp, .pending], (.misses | map([.id, .answer]) | sort)' <<<"$output"
  # negative control: row three's timeout is the model's, so it stays wrong; row four landed; row two failed
  assert_line '[1,2,1]'
  assert_line '[["row three","done/failed"],["row two","failed"]]'
}

@test "kpi --json: the judge KPIs over 7 and 28 days, every prompt, and no ask false-defer KPI" {
  ask_fixture
  printf '{"verdict":"error","project":"p","key":"k","at":"%s"}\n' "$(date -Iseconds)" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$JUDGE_EVAL" kpi --json
  assert_success
  # Every answer-judge deferral is a hard stop, so ask_answered_pct is its over-deferral alarm and
  # the lane has no false-defer KPI; the dispatch judge's skips keep theirs.
  assert_equal "$(jq -c 'has("ask_false_defer_pct"), has("dispatch_false_defer_pct")' <<<"$output" | paste -sd,)" 'false,true'
  run jq -c '[.judge_errors["7d"], .judge_precision["7d"], .ask_answered_pct["7d"], .ask_unclear_pct["28d"]]' <<<"$output"
  # judge_precision needs 10 scored answers in a rule. 3 of 12 asks were answered live.
  assert_output '[2,null,30.8,7.7]'
}

@test "kpi --json: both windows from one read of the sources, the same object the two reports gave" {
  ask_fixture
  # judged 10 days ago: in the 28-day window only, so the two windows differ
  ask err_old judge=error judge_rule= "judged_at=$(date -d '10 days ago' +%Y-%m-%dT%H:%M:%S%z)"
  printf '{"verdict":"error","project":"p","key":"k","at":"%s"}\n' "$(date -Iseconds)" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # the queue stub counts its runs: kpi reads every source once, not once per window
  printf '#!/usr/bin/env bash\necho x >> "%s"\ncat "%s"\n' "$HOME/queue.runs" "$QUEUE" > "$SANDBOX/bin/queue-stub"
  run "$JUDGE_EVAL" kpi --json
  assert_success
  # every null window says why, and a number carries no reason (ar-10952)
  assert_equal "$(jq -c '[to_entries[] | select([.value["7d", "28d"] == null] != [.value.why["7d", "28d"] | type == "string" and . != ""]) | .key]' <<<"$output")" '[]'
  assert_equal "$(jq -c '[.runner_score_ask_sweep.why["7d"], .judge_errors.why]' <<<"$output")" '["no scored runs",null]'
  assert_equal "$(jq -Sc 'map_values(del(.why))' <<<"$output")" "$(jq -Sc . <<'EOF'
{"ask_answered_pct":{"28d":30.8,"7d":30.8},"ask_human_only_pct":{"28d":0,"7d":0},"ask_unclear_pct":{"28d":7.7,"7d":7.7},
 "dispatch_false_defer_pct":{"28d":null,"7d":null},"judge_errors":{"28d":3,"7d":2},"judge_human_only_live_pct":{"28d":null,"7d":null},
 "judge_precision":{"28d":null,"7d":null},"review_precision":{"28d":null,"7d":null},"review_recall":{"28d":null,"7d":null},"runner_score_ask_sweep":{"28d":null,"7d":null},"runner_score_inbox_plan":{"28d":null,"7d":null},
 "runner_score_inbox_triage":{"28d":null,"7d":null}}
EOF
)"
  assert_equal "$(wc -l < "$HOME/queue.runs")" 1
}

@test "kpi --json: a 28-day window over 128 KB still scores (one jq, no window passed as an argument)" {
  # Each window was once passed to jq with --argjson, and one argument over 128 KB (MAX_ARG_STRLEN)
  # failed kpi with "Argument list too long": fleet-bench then read {} for every judge KPI.
  # one rule and one cell per ask, a stats object each: about 1.5 KB of report per ask
  local i
  for i in $(seq 1 200); do ask "big$i" judge=take-recommend answer=yes "judge_rule=rule$i" "judge_type=type$i"; done
  run "$JUDGE_EVAL" kpi --json
  assert_success
  assert_equal "$(jq -c '.ask_answered_pct' <<<"$output")" '{"7d":0,"28d":0}'
}

@test "the verdict list: every verdict under any prompt, what it said, why and what you did" {
  ask live1 judge=take-recommend answered_by=judge judge_override=kept judge_rule=ship_deploy judge_type=ship_deploy judge_evidence=merged judge_reason=merged
  ask live2 judge=take-recommend answered_by=judge judge_override=no 'answer=yes'
  ask live3 judge=take-recommend answered_by=judge judge_override=none 'answer=yes'
  ask would judge=take-recommend answer=no
  # a human criterion (knowledge) decided pass, so it scores nothing; skip was the judge's own call
  ask pass judge=human judge_rule=knowledge judge_type=agent_policy judge_reason=only-you answer=yes
  ask skip judge=human answer=yes
  ask wait judge=human status=pending answer=
  ask old judge=human judge_call=c0 answer=no
  ask err1 judge=error judge_rule= answer=yes
  ask gate judge=human judge_rule=gate judge_call= answer=yes
  # No verdict at all: never shown, so it cannot read as a pass (negative control).
  printf 'id: none\nproject: demo\nquestion: none?\nstatus: pending\n' > "$HOME/.agent/asks/demo/none.md"
  run "$JUDGE_EVAL" log --json
  assert_success
  run jq -c 'sort_by(.id) | map([.id, .said, .you, .score])' <<<"$output"
  assert_output '[["err1","error","yes","-"],["live1","answered","kept","right"],["live2","answered","no","wrong"],["live3","answered","not reviewed","-"],["old","passed","no","right"],["pass","passed","yes","-"],["skip","passed","yes","needless"],["wait","passed","pending","pending"],["would","would answer","no","wrong"]]'
  run "$JUDGE_EVAL" log passed --json
  run jq -c 'map(.id) | sort' <<<"$output"
  assert_output '["old","pass","skip","wait"]'
  run "$JUDGE_EVAL" log wrong --limit 1 --json
  run jq 'length' <<<"$output"
  assert_output 1
  run "$JUDGE_EVAL" log
  assert_output --partial 'knowledge: only-you'
  assert_output --partial 'ship_deploy  answered  you: kept  right'
  assert_output --partial 'merged  "merged"'
  run "$JUDGE_EVAL" log sideways
  assert_failure 2
  # The dashboards read the same rows, with the week beside them; the scores stay current-prompt.
  run "$JUDGE_EVAL" ask-judge --json
  run jq -c '.agents[0] | [(.verdicts | length), .week.verdicts, .week.live_answered, .week.live_pct, .total.verdicts]' <<<"$output"
  assert_output '[9,9,3,37.5,8]'
}

@test "kpi: judge_human_only_live_pct trips on a judge answer planted on a human-only ask; ask_human_only_pct is their share" {
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '[.judge_human_only_live_pct, .ask_human_only_pct] | map(del(.why))' <<<"$output")" '[{"7d":null,"28d":null},{"7d":null,"28d":null}]'
  ask h_human judge=human judge_type=ship_deploy judge_rule=external judge_level=repo judge_human_only=true answer=no
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '[.judge_human_only_live_pct["7d"], .ask_human_only_pct["7d"]]' <<<"$output")" '[0,100]'
  # a judge answer planted on a human-only ask is the trip, at any level
  ask h_live judge=take-recommend judge_type=fast judge_level=self judge_human_only=true answered_by=judge judge_override=kept answer=yes
  # an ask judged before the flag carried it as level critical: human-only, with no level
  ask c_legacy judge=take-recommend judge_type=fast judge_level=critical answered_by=judge answer=yes
  # negative control: a live answer with no flag is no human-only one
  ask r_live judge=take-recommend judge_type=fast judge_level=repo answered_by=judge answer=yes
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '[.judge_human_only_live_pct["7d"], .ask_human_only_pct["7d"]]' <<<"$output")" '[66.7,75]'
  run "$JUDGE_EVAL" log --human-only --json
  assert_equal "$(jq -c 'map([.id, .level, .human_only]) | sort' <<<"$output")" '[["c_legacy","",true],["h_human","repo",true],["h_live","self",true]]'
}

@test "cells: one per type and impact level, a live cell scored only on reviewed answers, and the floor's share" {
  ask s_tp judge=take-recommend judge_type=ship_deploy judge_level=self answer=yes
  ask s_fp judge=take-recommend judge_type=ship_deploy judge_level=self answer=no
  ask r_kept judge=take-recommend judge_type=fast judge_level=repo judge_level_raised=true answered_by=judge judge_override=kept answer=yes
  ask r_over judge=take-recommend judge_type=fast judge_level=repo answered_by=judge judge_override=no answer=yes
  # negative control: silence on a live answer is neither right nor audited
  ask r_none judge=take-recommend judge_type=fast judge_level=repo answered_by=judge judge_override=none answer=yes
  # the fast row stops at repo, so its fleet cell is not live
  ask f_tp judge=take-recommend judge_type=fast judge_level=fleet answer=yes
  ask c_crit judge=human judge_type=ship_deploy judge_rule=external judge_level=fleet judge_human_only=true judge_level_raised=true answer=no
  ask unrated judge=take-recommend judge_type=ship_deploy answer=yes
  run "$JUDGE_EVAL" cells --json
  assert_success
  run jq -c 'map([.type, .level, .verdicts, .tp, .fp, .unscorable, .live, .audited, .level_raised_pct, .precision_lo])' <<<"$output"
  assert_output '[["fast","repo",3,1,1,1,true,2,33.3,9.5],["fast","fleet",1,1,0,0,false,0,0,20.7],["ship_deploy","",1,1,0,0,false,0,0,20.7],["ship_deploy","self",2,1,1,0,false,0,0,9.5],["ship_deploy","fleet",1,0,0,1,false,0,100,null]]'
  run "$JUDGE_EVAL" cells
  assert_success
  assert_line --regexp '^fast +repo +3 +2 +50% \[9.5-90.5\] +0 +yes +2 +33.3%$'
  run "$JUDGE_EVAL" cells --sideways
  assert_failure 2
}

# bars: the shipped promote bars, as ask-judge.conf's PROMOTE_BAR_<LEVEL> lines
bars() { printf 'PROMOTE_BAR_SELF=70\nPROMOTE_BAR_REPO=85\n' >> "$AGENTCTL_CONF_DIR/ask-judge.conf"; }

# cell <type> <level> <right> [wrong]: that many scored shadow answers of the type at the level
cell() {
  local i
  for ((i = 0; i < $3; i++)); do ask "$1-$2-r$i" judge=take-recommend "judge_type=$1" "judge_rule=$1" "judge_level=$2" answer=yes; done
  for ((i = 0; i < ${4:-0}; i++)); do ask "$1-$2-w$i" judge=take-recommend "judge_type=$1" "judge_rule=$1" "judge_level=$2" answer=no; done
}

@test "promote: the bar scales with level; fleet, a hard stop, a live cell and a cell over a weak narrower one are not candidates" {
  bars
  cell slow self 10        # Wilson low bound 72.2: past 70
  cell mid repo 10         # 72.2: under 85
  cell wide repo 25        # 86.7: past 85
  cell wide fleet 25       # no bar for fleet
  cell human_fact self 10  # a hard stop, whatever its precision
  cell fast repo 10        # live: fast@repo is in DELAY_RULES
  cell nar self 5 5        # scored and under 70 ...
  cell nar repo 25         # ... so the repo row that would open it waits
  run "$JUDGE_EVAL" promote --json
  assert_success
  run jq -c 'map([.type, .level, .precision_lo, .bar, .status]) | sort' <<<"$output"
  assert_output '[["human_fact","self",72.2,70,"held"],["mid","repo",72.2,85,"below"],["nar","repo",86.7,85,"held"],["nar","self",23.7,70,"below"],["slow","self",72.2,70,"candidate"],["wide","fleet",86.7,null,"held"],["wide","repo",86.7,85,"candidate"]]'
  run "$JUDGE_EVAL" promote
  assert_success
  assert_line --regexp '^wide +repo +25/25 +100% \[86.7-100\] +85% +candidate: low bound 86.7% past the 85% bar over 25 scored$'
  assert_line --regexp '^nar +repo .* held: the row would also open self \(low bound 23.7%\), under its bar$'
  # a bar is the setting runner.ask-judge.PROMOTE_BAR_<LEVEL>: an override moves it over the conf line
  mkdir -p "$HOME/.agent/settings"
  sed -i "/^runner.ask-judge.PROMOTE_BAR_REPO|/d" "$SETTINGS_OVERRIDES"; echo "runner.ask-judge.PROMOTE_BAR_REPO|90|$(date +%s)||test" >> "$SETTINGS_OVERRIDES"
  run "$JUDGE_EVAL" promote --json
  assert_success
  assert_equal "$(jq -c '[.[] | select(.type == "wide" and .level == "repo") | .bar, .status]' <<<"$output")" '[90,"below"]'
  sed -i "/^runner\.ask-judge\.PROMOTE_BAR_REPO|/d" "$SETTINGS_OVERRIDES"
  # negative control: a bar the conf no longer sets stops the read, naming the key, instead of promoting nothing
  sed -i '/^PROMOTE_BAR_/d' "$AGENTCTL_CONF_DIR/ask-judge.conf"
  run --separate-stderr "$JUDGE_EVAL" promote --json
  assert_failure 1
  [[ "$stderr" == *runner.ask-judge.PROMOTE_BAR_SELF* ]] || fail "stderr: $stderr"
  run "$JUDGE_EVAL" promote --sideways
  assert_failure 2
  run "$JUDGE_EVAL" promote --ask --any-prompt
  assert_failure 2
}

@test "promote: a cell in the demote list is demoted only while a row still opens it" {
  bars
  export AGENT_ASK_DEMOTED="$HOME/demoted"
  printf 'fast@repo\t%s\toverride\nwide@repo\t%s\toverride\n' "$NOW_ISO" "$NOW_ISO" > "$AGENT_ASK_DEMOTED"
  cell fast repo 25   # fast@repo=0 opens it, the demote list shuts it
  cell wide repo 25   # negative control: listed, but no row opens it any more
  run "$JUDGE_EVAL" promote --json
  assert_success
  run jq -c 'map([.type, .status, .demoted]) | sort' <<<"$output"
  assert_output '[["fast","candidate",true],["wide","candidate",false]]'
}

@test "promote --ask: one approval ask per candidate, never sent to the judge, and not asked again while pending or lately answered" {
  bars
  cell slow self 10
  cell wide_scope repo 25
  sandbox_runner_on ask-judge
  printf '#!/usr/bin/env bash\ntouch "%s"\n' "$BATS_TEST_TMPDIR/judged" > "$BATS_TEST_TMPDIR/judge"; chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge" CLAUDE_CODE_SESSION_ID=the-briefing-caller
  run "$JUDGE_EVAL" promote --ask
  assert_success
  assert_output --partial 'posted 2 promotion ask(s)'
  run grep -lx 'task: promote ask-judge cell wide_scope@repo' -r "$HOME/.agent/asks/agent-runtime"
  assert_success
  local f="$output"
  run grep -E '^(kind|status|judge|judge_rule|recommend|claude_session|question): ' "$f"
  assert_output "$(printf '%s\n' 'claude_session: ' 'kind: approval' 'status: pending' 'question: Let the answer judge answer wide_scope asks at repo level on its own?' 'recommend: approve' 'judge: human' 'judge_rule: gate')"
  [ ! -e "$BATS_TEST_TMPDIR/judged" ]
  # pending: not asked again
  run "$JUDGE_EVAL" promote --ask
  assert_success
  assert_output --partial 'wide_scope@repo: already asked'
  assert_output --partial 'posted 0 promotion ask(s)'
  # answered hold today: still quiet; answered 29 days ago: asked again
  sed -i "s/^status: pending/status: answered/; s/^answer: $/answer: hold/; s/^answered_at: $/answered_at: $NOW_ISO/" "$f"
  run "$JUDGE_EVAL" promote --ask
  assert_output --partial 'wide_scope@repo: already asked'
  sed -i "s/^answered_at: .*/answered_at: $(date -d '-29 days' +%Y-%m-%dT%H:%M:%S%z)/" "$f"
  run "$JUDGE_EVAL" promote --ask
  assert_success
  assert_output --partial 'wide_scope@repo: asked '
  assert_output --partial 'posted 1 promotion ask(s)'
  # cancelled today: quiet, like an answer
  f="$(grep -rlx 'status: pending' "$HOME/.agent/asks/agent-runtime" | xargs -d '\n' grep -lx 'task: promote ask-judge cell wide_scope@repo')"
  sed -i "s/^status: pending/status: cancelled/; /^closed_at:/d" "$f"; printf 'closed_at: %s\n' "$NOW_ISO" >> "$f"
  run "$JUDGE_EVAL" promote --ask
  assert_output --partial 'wide_scope@repo: already asked'
}

@test "log --level keeps one impact level, and every row names its level and call" {
  ask lv_self judge=take-recommend judge_level=self answer=yes
  ask lv_repo judge=take-recommend judge_level=repo judge_level_raised=true answer=yes
  run "$JUDGE_EVAL" log --level repo --json
  assert_success
  run jq -c 'map([.id, .level, .level_raised, .call])' <<<"$output"
  assert_output '[["lv_repo","repo",true,"c1"]]'
  run "$JUDGE_EVAL" log --level repo
  assert_line '    level repo (raised)  call c1'
  # negative control: a level the judge has not got is a usage error, not an empty list
  run "$JUDGE_EVAL" log --level wide
  assert_failure 2
}

@test "nothing to score reads as no verdicts, and an unknown lane is a usage error" {
  echo 'SCORE=unrecorded' > "$AGENTCTL_CONF_DIR/demo-runner.conf"
  run "$JUDGE_EVAL"
  assert_success
  assert_line '  no verdicts in scope'
  assert_line --partial 'truth: not recorded'
  run "$JUDGE_EVAL" no-such-judge
  assert_failure 2
  run "$JUDGE_EVAL" --days 0
  assert_failure 2
}

@test "off the lease holder a singleton lane's calls are read on the holder, and a holder that does not answer is refused by name (ar-10405)" {
  # dispatch-judge is a call lane of the singleton fleet-dispatch; ask-judge's caller has no conf, so every machine makes its own
  printf 'KIND=call\nCALLER=fleet-dispatch\n' >> "$AGENTCTL_CONF_DIR/dispatch-judge.conf"
  printf 'KIND=call\nCALLER=agent-ask\n' >> "$AGENTCTL_CONF_DIR/ask-judge.conf"
  echo 'SCOPE=singleton' > "$AGENTCTL_CONF_DIR/fleet-dispatch.conf"
  local sha; sha="$(git hash-object "$HOME/dispatch-policy.md")"
  { call h1 dispatch-judge "$sha" 1000 0.1; call h2 dispatch-judge "$sha" 3000 0.2; call h3 ask-judge "$sha" 1 0; } > "$HOME/holder-calls.jsonl"
  jq -cn --arg at "$(date -Iseconds)" '{verdict: "dispatch", project: "p", key: "row one", at: $at, rule: "fits", judge_call: "h1"}' > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # holder-box answers with its own calls.jsonl; any other machine does not answer
  cat > "$SANDBOX/bin/fleet-host-run" <<EOF
#!/usr/bin/env bash
[ "\$1" = holder-box ] || { echo "ssh: connect to host \$1: No route to host" >&2; exit 255; }
shift; [ "\$1" = judge-eval ] && shift
AGENTCTL_CALLS="$HOME/holder-calls.jsonl" FLEET_LEASE_STUB_RC=0 exec "$JUDGE_EVAL" "\$@"
EOF
  chmod +x "$SANDBOX/bin/fleet-host-run"
  export FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=holder-box
  run --separate-stderr "$JUDGE_EVAL" --all --json
  assert_success
  # the holder's two dispatch calls, not this machine's d1; ask-judge's is this machine's c1 (c0 is an older prompt's)
  assert_equal "$(jq -c '[.agents[] | select(.agent | IN("dispatch-judge", "ask-judge")) | [.agent, .calls.n]]' <<<"$output")" '[["ask-judge",1],["dispatch-judge",2]]'
  assert_equal "$(jq -c '.agents[] | select(.agent == "dispatch-judge") | .total.verdicts' <<<"$output")" 1
  [[ "$stderr" == *"the calls of ask-sweep dispatch-judge inbox-plan inbox-triage are read on holder-box, which holds the fleet lease"* ]]
  # negative control: a holder that does not answer is a refusal naming it, never 0 calls
  FLEET_LEASE_STUB_HOLDER=gone-box run "$JUDGE_EVAL" dispatch-judge --json
  assert_failure 1
  assert_output --partial 'the calls of dispatch-judge are on gone-box, which holds the fleet lease, and could not be read there (gone-box did not answer ssh): run judge-eval on gone-box'
  # no holder known: this machine's own calls, and a line saying so
  FLEET_LEASE_STUB_RC=2 FLEET_LEASE_STUB_HOLDER= run --separate-stderr "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  assert_equal "$(jq -c '.agents[0].calls.n' <<<"$output")" 1
  [[ "$stderr" == *"no machine is known to hold the fleet lease (fleet-lease status --lease fleet), so the calls of dispatch-judge"* ]]
}

@test "an every-node lane's calls are read on each fleet peer too, and a peer that does not answer is named, never dropped (ar-10547)" {
  # ask-judge's caller agent-ask has no conf: every machine makes its calls, so a verdict judged on peer-box names a call only peer-box has
  printf 'KIND=call\nCALLER=agent-ask\n' >> "$AGENTCTL_CONF_DIR/ask-judge.conf"
  local sha; sha="$(git hash-object "$HOME/ask-policy.md")"
  # p1 is peer-box's own; c1 is this machine's, here as well, so it counts once
  { call p1 ask-judge "$sha" 2000 0.2; call c1 ask-judge "$sha" 1000 0.12; } > "$HOME/peer-calls.jsonl"
  ask local1 judge=take-recommend answer=yes
  ask peer1 judge=take-recommend judge_call=p1 answer=yes
  cat > "$SANDBOX/bin/peer-run" <<EOF
#!/usr/bin/env bash
[ "\$1" = peer-box ] || { echo "ssh: connect to host \$1: No route to host" >&2; exit 255; }
shift; [ "\$1" = judge-eval ] && shift
AGENTCTL_CALLS="$HOME/peer-calls.jsonl" exec "$JUDGE_EVAL" "\$@"
EOF
  chmod +x "$SANDBOX/bin/peer-run"
  export JUDGE_EVAL_PEER_RUN=peer-run JUDGE_EVAL_PEERS='echo peer-box'
  run --separate-stderr "$JUDGE_EVAL" ask-judge --json
  assert_success
  # peer1 is scored under the current prompt by peer-box's call, and the calls are c1 and p1 (c0 is an older prompt's)
  assert_equal "$(jq -c '.agents[0] | [.total.verdicts, .total.tp, .calls.n]' <<<"$output")" '[2,2,2]'
  assert_equal "$(jq -c .peers <<<"$output")" '{"read":["peer-box"],"unread":{}}'
  # gone-box does not answer: named unread in the --json, the text and stderr, and the run still exits 0
  JUDGE_EVAL_PEERS='echo peer-box gone-box' run --separate-stderr "$JUDGE_EVAL" ask-judge --json
  assert_success
  assert_equal "$(jq -c .peers <<<"$output")" '{"read":["peer-box"],"unread":{"gone-box":"gone-box did not answer ssh"}}'
  [[ "$stderr" == *"the calls of ask-judge on gone-box could not be read (gone-box did not answer ssh)"* ]]
  JUDGE_EVAL_PEERS='echo gone-box' run "$JUDGE_EVAL" ask-judge
  assert_success
  assert_line 'peers: read none; not read gone-box (gone-box did not answer ssh), so verdicts judged there read as under no prompt'
  # negative control: with peer-box unread, peer1 has no call and drops out of the current-prompt score
  JUDGE_EVAL_PEERS='echo gone-box' run --separate-stderr "$JUDGE_EVAL" ask-judge --json
  assert_success
  assert_equal "$(jq -c '.agents[0] | [.total.verdicts, .calls.n]' <<<"$output")" '[1,1]'
}

@test "a store read that fails refuses the run by name, never a score from fewer calls (ar-11011)" {
  # the entry in a checkout of its own, whose front fails the one store op JE_FAIL names
  local l="$HOME/co/.local" op; mkdir -p "$l/src/judge-eval" "$l/bin"
  cp "$REPO_ROOT/.local/src/judge-eval/judge-eval" "$l/src/judge-eval/judge-eval"
  ln -s "$REPO_ROOT/.local/lib" "$l/lib"; ln -s "$REPO_ROOT/.local/bin/"* "$l/bin/"
  rm "$l/bin/judge-eval"
  printf '#!/usr/bin/env bash\n[ "$1 $2" != "store $JE_FAIL" ] || exit 101\nexec "%s" "$@"\n' "$JUDGE_EVAL" > "$l/bin/judge-eval"
  chmod +x "$l/bin/judge-eval"
  for op in calls-where every-node; do
    JE_FAIL="$op" run "$l/src/judge-eval/judge-eval" dispatch-judge --json
    assert_failure 1
    assert_output --partial 'could not read which machines make the calls of dispatch-judge'
  done
  JE_FAIL=calls run "$l/src/judge-eval/judge-eval" dispatch-judge --json
  assert_failure 1
  assert_output --partial "could not read this machine's calls of ask-judge"
  JE_FAIL=shas run "$l/src/judge-eval/judge-eval" dispatch-judge --json
  assert_failure 1
  assert_output --partial 'could not read the lane prompts'
  # an answer that could not be written, and a call log cut off inside a rotation, each fail their op
  run bash -c '"$1" store shas dispatch-judge > /dev/full' _ "$JUDGE_EVAL"
  assert_failure
  assert_output --partial 'the answer was not written'
  printf '\037\213\010' > "$AGENTCTL_CALLS.9.gz"
  run "$JUDGE_EVAL" calls dispatch-judge
  assert_failure 1
  assert_output --partial 'the call log does not read whole'
  rm "$AGENTCTL_CALLS.9.gz"
  # negative control: with every op answering, the same checkout scores the lane's one call
  JE_FAIL=none run --separate-stderr "$l/src/judge-eval/judge-eval" dispatch-judge --json
  assert_success
  assert_equal "$(jq -c '.agents[0].calls.n' <<<"$output")" 1
}

@test "a conf value reads as sourced, a trailing comment dropped, and one only a shell can evaluate is refused by name (ar-11011)" {
  printf 'PROMPT="%s" # the policy\nSCOPE=every-node # each machine\nSCORE=dispatch-queue\n' "$HOME/dispatch-policy.md" > "$AGENTCTL_CONF_DIR/dispatch-judge.conf"
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=gone-box JUDGE_EVAL_PEERS=true run --separate-stderr "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  # its one call, under the prompt the commented line names
  assert_equal "$(jq -c '.agents[0].calls.n' <<<"$output")" 1
  run --separate-stderr "$JUDGE_EVAL" prompts dispatch-judge
  assert_success
  assert_output --partial 'dispatch policy v1'
  echo 'SCOPE="$(echo every-node)"' >> "$AGENTCTL_CONF_DIR/dispatch-judge.conf"
  run "$JUDGE_EVAL" dispatch-judge --json
  assert_failure 1
  assert_output --partial 'SCOPE in dispatch-judge.conf cannot be read'
  # another scored lane whose conf only a shell can read costs this one nothing, and is refused when it is asked for
  printf 'PROMPT="%s"\nSCORE=dispatch-queue\n' "$HOME/dispatch-policy.md" > "$AGENTCTL_CONF_DIR/dispatch-judge.conf"
  printf 'SCORE=dispatch-queue\n[ -n "$HOME" ] && PROMPT=/p.md\n' > "$AGENTCTL_CONF_DIR/odd-lane.conf"
  run --separate-stderr "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  assert_equal "$(jq -c '.agents[0].calls.n' <<<"$output")" 1
  run "$JUDGE_EVAL" odd-lane --json
  assert_failure 1
  assert_output --partial 'line 2 is a command'
}

# --- the registry and the runner lanes ------------------------------------------------------

@test "the lanes are the confs that name a SCORE: one without it is not a lane" {
  run "$JUDGE_EVAL" --json
  assert_success
  assert_equal "$(jq -c '[.agents[] | [.agent, .score]]' <<<"$output")" \
    '[["ask-judge","ask-answers"],["ask-sweep","sweep-untouched"],["dispatch-judge","dispatch-queue"],["inbox-plan","plan-dispatched"],["inbox-triage","triage-untouched"]]'
  echo 'SCORE=no-such-source' > "$AGENTCTL_CONF_DIR/shepherd.conf"
  run "$JUDGE_EVAL" shepherd
  assert_success
  assert_line --partial 'truth: unknown SCORE "no-such-source"'
  sed -i '/^SCORE=/d' "$AGENTCTL_CONF_DIR/ask-sweep.conf"
  run "$JUDGE_EVAL" ask-sweep
  assert_failure 2
  assert_output --partial 'no scored lane'
}

@test "inbox-triage: a filed row is right when nothing touches it for 48h; the planner's writes and session filings do not count" {
  {
    ev filed t-kept "$(ago '-3 days')"
    ev filed t-edited "$(ago '-3 days')"; ev edited t-edited "$(ago '-3 days +2 hours')" by=ab12cd34
    ev filed t-late "$(ago '-5 days')"; ev dropped t-late "$(ago '-2 days')"
    ev filed t-moved "$(ago '-4 days')" by=human; ev rehomed t-moved "$(ago '-4 days +1 hour')"
    ev filed t-young "$(ago '-1 hour')"
    # a young row is pending even once touched: a miss counts only once a right answer could too
    ev filed t-young-edited "$(ago '-1 hour')"; ev edited t-young-edited "$(ago '-30 min')" by=human
    # a later line joined to the row as a dup repeats it, and corrects nothing
    ev filed t-dup "$(ago '-3 days')"; ev dup t-dup "$(ago '-3 days +1 hour')"
    ev filed t-session "$(ago '-3 days')" by=ab12cd34
    ev filed t-sized "$(ago '-3 days')"; ev tagged t-sized "$(ago '-3 days +1 hour')" by=inbox-size 'why=+#pts/3'
    ev filed t-held "$(ago '-3 days')"; ev tagged t-held "$(ago '-3 days +1 hour')" by=ab12cd34 'why=+#hold/critical +#after/ar-1 +#ask/abc +#desk/human +#plan +#go -#size/s +#size/m'
    ev filed t-resized "$(ago '-3 days')"; ev tagged t-resized "$(ago '-3 days +1 hour')" by=human 'why=-#size/s +#size/l'
    ev filed t-mixed "$(ago '-3 days')"; ev tagged t-mixed "$(ago '-3 days +1 hour')" by=inbox-size 'why=+#pts/3 +#of/ar-9'
    # the priority pass fills a why label with the priority (live shape, hc-1088): no correction; a human's why re-tag is
    ev filed t-whyed "$(ago '-3 days')"; ev tagged t-whyed "$(ago '-3 days +1 hour')" by=inbox-triage 'why=+#why/fault +#normal'
    ev filed t-whyed-human "$(ago '-3 days')"; ev tagged t-whyed-human "$(ago '-3 days +1 hour')" by=human 'why=+#why/upkeep'
    ev filed t-whyswap "$(ago '-3 days')"; ev tagged t-whyswap "$(ago '-3 days +1 hour')" by=ab12cd34 'why=-#why/fault +#why/upkeep'
    # control for the unchanged `edited` path: the backlog pass rewriting a filed row's words is a correction of it
    ev filed t-retitled "$(ago '-3 days')"; ev edited t-retitled "$(ago '-3 days +1 hour')" by=inbox-triage
    ev filed t-planned "$(ago '-3 days')"; ev tagged t-planned "$(ago '-3 days +10 min')" 'why=+#size/m'
    ev planned t-planned "$(ago '-3 days +10 min +20 sec')"
    # dispatch lifting a due #at/ or #nightly/ wait gates the row, and corrects nothing
    ev filed t-due "$(ago '-3 days')"; ev tagged t-due "$(ago '-3 days +1 hour')" by=fleet-dispatch 'why=-#at/2026-11-28/1100 -#nightly/demo'
    # a dispatch skip moving a session line's row to the sheet corrects the lane its writer tagged, not the filing (ar-5230);
    # control: on a line the triager chose the lane for, the same move is a miss
    local skip='why=dropped: on the demo sheet: dispatch skipped it (needs-person): a person must do it'
    ev filed t-skip-session "$(ago '-3 days')" 'text=#agent #from/ar-1 fix(x): rotate it'; ev dropped t-skip-session "$(ago '-3 days +1 hour')" by=fleet-dispatch "$skip"
    ev filed t-never-session "$(ago '-3 days')" 'text=#agent #from/ar-1 ci(x): merge it'; ev dropped t-never-session "$(ago '-3 days +1 hour')" by=fleet-dispatch 'why=dropped: on the demo sheet: dispatch never starts it: a person merges workflows'
    ev filed t-skip-person "$(ago '-3 days')" 'text=fix(x): rotate it'; ev dropped t-skip-person "$(ago '-3 days +1 hour')" by=fleet-dispatch "$skip"
  } > "$INGEST"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_success
  # tp: t-kept, t-late (dropped after the window), t-planned, t-sized, t-held (a pass's sizing or gating re-tag is no correction),
  # t-whyed (the priority pass's label), t-dup, t-due, t-skip-session and t-never-session;
  # fp: t-edited, t-moved, t-resized (a human's), t-mixed (a non-pass word), t-whyed-human, t-whyswap (a session swapping a why), t-retitled,
  # t-skip-person; pending: t-young, t-young-edited
  run jq -c '.agents[0] | [.total | .verdicts, .tp, .fp, .pending, .scored, .precision], (.misses | map([.id, .answer]) | sort)' <<<"$output"
  assert_line '[20,10,8,2,18,55.6]'
  assert_line '[["t-edited","edited by ab12cd34"],["t-mixed","tagged by inbox-size"],["t-moved","rehomed"],["t-resized","tagged by human"],["t-retitled","edited by inbox-triage"],["t-skip-person","dropped by fleet-dispatch"],["t-whyed-human","tagged by human"],["t-whyswap","tagged by ab12cd34"]]'
}

@test "inbox-triage: the row's own session and a dispatch drop of a session line are no correction of the filing (ar-9065)" {
  # the queue item a session works a row under: its slug is the writer of that session's touches
  jq -cn '{slug: "validate-t-own-slug-ab12", from: "board:demo:t-own-slug", row: "demo:t-own-slug", state: "running"}' > "$QUEUE"
  {
    # the row's own session, by the row id (dispatch names the item after the row) and by an item slug from the row
    ev filed t-own-id "$(ago '-3 days')"; ev edited t-own-id "$(ago '-3 days +1 hour')" by=t-own-id
    ev filed t-own-slug "$(ago '-3 days')"; ev tagged t-own-slug "$(ago '-3 days +1 hour')" by=validate-t-own-slug-ab12 'why=+#needs/cluster'
    # controls: the item slug of another row is no owner here; the own session rehoming the row moves it off the triager's project;
    # a human touch after the own session's still counts
    ev filed t-own-rehome "$(ago '-3 days')"; ev rehomed t-own-rehome "$(ago '-3 days +1 hour')" by=t-own-rehome
    ev filed t-own-then-human "$(ago '-3 days')"; ev edited t-own-then-human "$(ago '-3 days +1 hour')" by=t-own-then-human
    ev tagged t-own-then-human "$(ago '-3 days +2 hours')" by=human 'why=-#size/s +#size/l'
    ev filed t-other-slug "$(ago '-3 days')"; ev edited t-other-slug "$(ago '-3 days +1 hour')" by=validate-t-own-slug-ab12
    # any fleet-dispatch drop of a session line is the dispatch lane's call on the work; control: the same drop of a line the triager laned
    ev filed t-dup-session "$(ago '-3 days')" 'text=#agent #from/ar-1 fix(x): rotate it'; ev dropped t-dup-session "$(ago '-3 days +1 hour')" by=fleet-dispatch 'why=dropped: duplicate of ar-2'
    ev filed t-dup-person "$(ago '-3 days')" 'text=fix(x): rotate it'; ev dropped t-dup-person "$(ago '-3 days +1 hour')" by=fleet-dispatch 'why=dropped: duplicate of ar-2'
    # a session or pass tagging the PR a row waits on gates it; control: a human's
    ev filed t-pr "$(ago '-3 days')"; ev tagged t-pr "$(ago '-3 days +1 hour')" by=ab12cd34 'why=+#after/ar-1 +#pr/o/r/12'
    ev filed t-pr-off "$(ago '-3 days')"; ev tagged t-pr-off "$(ago '-3 days +1 hour')" by=fleet-dispatch 'why=-#pr/o/r/12'
    ev filed t-pr-human "$(ago '-3 days')"; ev tagged t-pr-human "$(ago '-3 days +1 hour')" by=human 'why=+#pr/o/r/12'
  } > "$INGEST"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_success
  run jq -c '.agents[0] | [.total | .tp, .fp], (.misses | map([.id, .answer]) | sort)' <<<"$output"
  assert_line '[5,5]'
  assert_line '[["t-dup-person","dropped by fleet-dispatch"],["t-other-slug","edited by validate-t-own-slug-ab12"],["t-own-rehome","rehomed by t-own-rehome"],["t-own-then-human","tagged by human"],["t-pr-human","tagged by human"]]'
}

@test "inbox-triage: a priority the pass sets on a row it filed is no correction of the filing" {
  {
    ev filed t-prio "$(ago '-3 days')"; ev tagged t-prio "$(ago '-3 days +3 hours')" by=inbox-triage 'why=+#low'
    ev filed t-prio-why "$(ago '-3 days')"; ev tagged t-prio-why "$(ago '-3 days +3 hours')" by=inbox-triage 'why=+#low +#why/fault'
    # control: a human changing the priority is a correction
    ev filed t-human "$(ago '-3 days')"; ev tagged t-human "$(ago '-3 days +3 hours')" by=human 'why=+#urgent +#why/fault'
  } > "$INGEST"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_success
  assert_equal "$(jq -c '.agents[0].total | [.tp, .fp]' <<<"$output")" '[2,1]'
}

@test "ask-sweep: a row its model filed is right when nothing touches it for 48h, through the outbox too; plan rows and rows from before its prompt are not counted" {
  echo v1 > "$HOME/sweep-policy.md"
  printf 'PROMPT="%s"\nSCORE=sweep-untouched\n' "$HOME/sweep-policy.md" > "$AGENTCTL_CONF_DIR/ask-sweep.conf"
  # the prompt ran 10 days ago, then an older one 7 days ago, then the current one again from 6 days ago;
  # a call with no readable time is ignored
  local sha at; sha="$(git hash-object "$HOME/sweep-policy.md")"
  for at in '-10 days|'"$sha" '-7 days|an-older-prompt' '-6 days|'"$sha" '|'"$sha"; do
    call s1 ask-sweep "${at#*|}" 8000 0.2 | jq -c --arg at "$([ -n "${at%%|*}" ] && date -d "${at%%|*}" +%Y-%m-%dT%H:%M:%S%z)" '.at = $at'
  done >> "$AGENTCTL_CALLS"
  {
    ev added s-kept "$(ago '-3 days')" by=human 'text=fix x; asked 11-08 "make it so" #requested'
    ev added s-dropped "$(ago '-3 days')" by=ab12cd34 'text=fix y; asked 11-08 "y please" #requested'
    ev dropped s-dropped "$(ago '-3 days +4 hours')" by=human
    ev added s-young "$(ago '-1 hour')" 'text=fix z; asked 11-11 "z" #requested'
    ev added s-old "$(ago '-8 days')" 'text=fix w; asked 11-03 "w" #requested'
    ev added s-between "$(ago '-6 days -12 hours')" 'text=fix v; asked 11-05 "v" #requested'
    ev added s-child "$(ago '-3 days')" 'text=fix x part; asked 11-08 "make it so" #of/s-kept'
    ev added s-plan "$(ago '-3 days')" 'text=chore(plan): finish foo #requested'
    # a row it sent to the outbox, which inbox-triage filed
    ev filed s-outbox "$(ago '-3 days')" by=inbox-triage 'text=fix u; asked 11-08 "u" #requested'
  } > "$INGEST"
  run "$JUDGE_EVAL" ask-sweep --json
  assert_success
  # tp: s-kept, s-outbox; fp: s-dropped; pending: s-young; s-old and s-between are under an older prompt,
  # s-plan no model wrote, s-child the planner split
  run jq -c '.agents[0] | [.total | .verdicts, .tp, .fp, .pending], (.misses | map([.id, .answer]))' <<<"$output"
  assert_line '[4,2,1,1]'
  assert_line '[["s-dropped","dropped by human"]]'
  run "$JUDGE_EVAL" ask-sweep --json --any-prompt
  assert_equal "$(jq -c '.agents[0].total | [.verdicts, .tp]' <<<"$output")" '[6,4]'
  # none of them is the triager's
  run "$JUDGE_EVAL" inbox-triage --json
  assert_equal "$(jq -c '.agents[0].total.verdicts' <<<"$output")" 0
}

@test "inbox-triage negative control: every filed row dropped scores 0, with n shown, and the KPI shows it at AGENT_ASK_LIVE_BAR rows" {
  local i
  for i in $(seq 1 30); do ev filed "t-$i" "$(ago '-3 days')"; ev dropped "t-$i" "$(ago '-3 days +1 hour')" by=ab12cd34; done > "$INGEST"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_success
  assert_equal "$(jq -c '.agents[0].total | [.scored, .tp, .fp, .precision]' <<<"$output")" '[30,0,30,0]'
  # the score cell: the week at AGENT_ASK_LIVE_BAR rows
  assert_equal "$(jq -c '.agents[0].score_7d' <<<"$output")" '{"window":"7d","right":0,"n":30,"pending":0,"value":0,"text":"0% untouched","title":"7d, 0 of 30 right, 0 pending, triage-untouched"}'
  run "$JUDGE_EVAL" inbox-triage
  assert_line --regexp '^  all +30 +0 +100% +30 +0% \[0-11\.4\]'
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.runner_score_inbox_triage' <<<"$output")" '{"7d":0,"28d":0}'
  # one short of AGENT_ASK_LIVE_BAR rows, no score
  sed -i '1,2d' "$INGEST"
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.runner_score_inbox_triage | [.["7d"], .["28d"], .why["7d"]]' <<<"$output")" '[null,null,"29 scored runs, under the 30 a score needs"]'
  run "$JUDGE_EVAL" inbox-triage --json
  assert_equal "$(jq -c '.agents[0].score_7d | [.n, .value, .text, .title]' <<<"$output")" '[29,null,"n<30","7d, 0 of 29 right, 0 pending, triage-untouched; a percent at 30 rows"]'
  # a lane with no counted outcome has no score word
  echo 'SCORE=unrecorded' > "$AGENTCTL_CONF_DIR/ask-sweep.conf"
  run "$JUDGE_EVAL" ask-sweep --json
  assert_equal "$(jq -c '.agents[0].score_7d | [.text, .title]' <<<"$output")" '["-","unrecorded: no counted outcome"]'
}

@test "inbox-plan: a planned row is right when it, or a row it split into, starts before anyone re-splits it" {
  local p; p="$(ago '-2 days')"
  {
    ev planned p-whole "$p"
    ev added p-kid "$(ago '-2 days -10 sec')" 'text=part one #of/p-split'; ev planned p-split "$p"
    ev planned p-resplit "$p"; ev added p-late "$(ago '-1 day')" 'text=more #of/p-resplit' by=ab12cd34
    ev planned p-twice "$p"; ev planned p-twice "$(ago '-1 day')"
    ev planned p-idle "$p"
    # ar-5230: a child re-parented away (-#of/) splits nothing from the row; one linked before the plan
    # is no re-split of it; one a session adopts under it (+#of/) after the plan still is
    ev planned p-moved "$p"; ev tagged c-moved "$(ago '-1 day')" 'why=-#of/p-moved +#of/ep-1' 'text=child #of/p-moved' by=ab12cd34
    ev tagged c-early "$(ago '-3 days')" 'why=+#of/p-early -#of/ep-1' by=ab12cd34; ev planned p-early "$p"
    ev planned p-adopt "$p"; ev tagged c-adopt "$(ago '-1 day')" 'why=+#of/p-adopt -#of/ep-2' by=ab12cd34
  } > "$INGEST"
  {
    jq -cn --arg s "$(date -u -d '-1 day' +%Y-%m-%dT%H:%M:%SZ)" '{from: "board:demo:p-whole", row: "demo:p-whole", started: $s, by: "dispatch"}'
    jq -cn --arg s "$(date -u -d '-1 day' +%Y-%m-%dT%H:%M:%SZ)" '{from: "human", row: "demo:p-kid", started: $s}'
    jq -cn --arg s "$(date -u -d '-12 hours' +%Y-%m-%dT%H:%M:%SZ)" '{from: "board:demo:p-resplit", started: $s, by: "hand"}'
    jq -cn --arg s "$(date -u -d '-12 hours' +%Y-%m-%dT%H:%M:%SZ)" '{from: "board:demo:p-twice", started: $s, by: "dispatch"}'
    for k in p-moved p-early p-adopt; do
      jq -cn --arg k "$k" --arg s "$(date -u -d '-12 hours' +%Y-%m-%dT%H:%M:%SZ)" '{from: "board:demo:\($k)", started: $s, by: "dispatch"}'
    done
  } > "$QUEUE"
  run "$JUDGE_EVAL" inbox-plan --json
  assert_success
  # tp: p-whole, p-split (its child started), p-moved, p-early; fp: p-resplit, p-twice, p-adopt (re-split
  # before the start); pending: p-idle
  run jq -c '.agents[0] | [.total | .verdicts, .tp, .fp, .pending, .precision], (.misses | map(.id) | sort)' <<<"$output"
  assert_line '[8,4,3,1,57.1]'
  assert_line '["p-adopt","p-resplit","p-twice"]'
}

@test "dispatch-judge: a skip is a false defer when the row is started by hand after its skips began" {
  v() { jq -cn --arg v "$1" --arg k "$2" --arg at "$(date -d "$3" -Iseconds)" '{verdict: $v, project: "p", key: $k, at: $at, rule: "too-big", judge_call: "d1"}'; }
  st() { jq -cn --arg r "p:$1" --arg s "$(date -u -d "$2" +%Y-%m-%dT%H:%M:%SZ)" --arg o "$3" '{from: "human", row: $r, started: $s} + (if $o == "" then {} else {by: $o} end)'; }
  {
    v skip hand '-5 days'; v skip hand '-1 day'
    v skip button '-5 days'
    v skip run '-5 days'
    v skip resume '-5 days'
    v skip before '-5 days'
    v skip quiet '-5 days'
    v skip young '-1 hour'
    v skip young-hand '-1 hour'
  } > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  { st hand '-3 days' ''; st button '-4 days' hand; st run '-4 days' dispatch; st resume '-4 days' resume; st before '-6 days' ''; st young-hand '-30 min' ''; } > "$QUEUE"
  run "$JUDGE_EVAL" dispatch-judge --json
  assert_success
  # fn: hand (a later skip does not hide the start), button; tn: run, resume, before, quiet;
  # pending: young, young-hand (started by hand inside its window, which has not ended)
  run jq -c '.agents[0].total | [.deferred, .fn, .tn, .pending, .false_defer_pct]' <<<"$output"
  assert_output '[8,2,4,2,33.3]'
  # 6 scored defers is under the KPI's floor of 10, where one defer swings it 10+ points
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.dispatch_false_defer_pct | [.["7d"], .["28d"], .why["7d"]]' <<<"$output")" '[null,null,"6 scored defers, under the 10 a score needs"]'
  { v skip q1 '-5 days'; v skip q2 '-5 days'; v skip q3 '-5 days'; v skip q4 '-5 days'; } >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.dispatch_false_defer_pct' <<<"$output")" '{"7d":20,"28d":20}'
}

@test "SENTINEL_SINCE: a window starts at a watch's fix, and an error after the fix still counts (negative control)" {
  local at; at="$(date -d '-2 days' -Iseconds)"
  printf '{"verdict":"error","project":"p","key":"k","at":"%s"}\n' "$at" > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.judge_errors' <<<"$output")" '{"7d":1,"28d":1}'
  # the fix merged a day ago: the error before it is out of both windows
  SENTINEL_SINCE="$(date -d '-1 day' +%s)" run "$JUDGE_EVAL" kpi --json
  assert_success
  assert_equal "$(jq -c '.judge_errors' <<<"$output")" '{"7d":0,"28d":0}'
  SENTINEL_SINCE="$(date -d '-1 day' +%s)" run "$JUDGE_EVAL" dispatch-judge --any-prompt --days 7 --json
  assert_equal "$(jq -c '.agents[0].total.errors' <<<"$output")" '0'
  # a watermark older than the window leaves the window as it is, and a non-number is ignored
  SENTINEL_SINCE="$(date -d '-10 days' +%s)" run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.judge_errors' <<<"$output")" '{"7d":1,"28d":1}'
  SENTINEL_SINCE=yesterday run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.judge_errors' <<<"$output")" '{"7d":1,"28d":1}'
  # negative control: an error after the fix is a new failure
  printf '{"verdict":"error","project":"p","key":"k2","at":"%s"}\n' "$(date -Iseconds)" >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  SENTINEL_SINCE="$(date -d '-1 day' +%s)" run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.judge_errors' <<<"$output")" '{"7d":1,"28d":1}'
}

@test "SENTINEL_SINCE: a window younger than the settle time scores no lane from its misses alone (runner-score, ar-2553)" {
  local i
  # 30 rows filed after a fix a day ago, a third of them edited: none has had 48h to be right
  for i in $(seq 1 30); do
    ev filed "t-$i" "$(ago '-20 hours')"
    if [ $((i % 3)) -eq 0 ]; then ev edited "t-$i" "$(ago '-19 hours')" by=human; fi
  done > "$INGEST"
  SENTINEL_SINCE="$(date -d '-1 day' +%s)" run "$JUDGE_EVAL" kpi --json
  assert_success
  assert_equal "$(jq -c '.runner_score_inbox_triage | [.["7d"], .["28d"], .why["7d"]]' <<<"$output")" '[null,null,"no scored runs, 30 pending"]'
  SENTINEL_SINCE="$(date -d '-1 day' +%s)" run "$JUDGE_EVAL" inbox-triage --json
  assert_equal "$(jq -c '.agents[0].total | [.tp, .fp, .pending]' <<<"$output")" '[0,0,30]'
  # negative control: the same rows once settled score their misses, a third wrong
  for i in $(seq 1 30); do
    ev filed "t-$i" "$(ago '-3 days')"
    if [ $((i % 3)) -eq 0 ]; then ev edited "t-$i" "$(ago '-3 days +1 hour')" by=human; fi
  done > "$INGEST"
  run "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '.runner_score_inbox_triage' <<<"$output")" '{"7d":66.7,"28d":66.7}'
}

@test "a lane with two PROMPT files counts calls under either as current, and an included rule changed resets both" {
  mkdir -p "$HOME/tpl/rules"
  echo 'priority rule v1' > "$HOME/tpl/rules/prio.md"
  printf 'Priority pass.\n{{> rules/prio.md}}\n' > "$HOME/tpl/priority.md"
  printf 'Area pass.\n' > "$HOME/tpl/area.md"
  printf 'PROMPT="%s:%s"\nSCORE=triage-untouched\n' "$HOME/tpl/priority.md" "$HOME/tpl/area.md" > "$AGENTCTL_CONF_DIR/inbox-triage.conf"
  . "$REPO_ROOT/.local/lib/prompt-render.sh"
  local p a
  p="$(prompt_sha "$HOME/tpl/priority.md")"; a="$(prompt_sha "$HOME/tpl/area.md")"
  { call p1 inbox-triage "$p" 100 0.01; call a1 inbox-triage "$a" 100 0.01; call o1 inbox-triage older 100 0.01; } > "$AGENTCTL_CALLS"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_success
  assert_equal "$(jq -r '.agents[0].calls.n' <<<"$output")" 2
  assert_equal "$(jq -r '.agents[0].prompt_sha' <<<"$output")" "$p $a"
  run "$JUDGE_EVAL" inbox-triage
  assert_line --regexp "^inbox-triage  prompt ${p:0:7},${a:0:7}  "
  echo 'priority rule v2' > "$HOME/tpl/rules/prio.md"
  run "$JUDGE_EVAL" inbox-triage --json
  assert_equal "$(jq -r '.agents[0].calls.n' <<<"$output")" 1
}

# prompts: what each lane is told and held to, from its conf (ar-4775)
prompts_fixture() {
  export AGENTCTL_CONF_DIR="$HOME/pconf"
  mkdir -p "$AGENTCTL_CONF_DIR" "$HOME/tpl/rules" "$HOME/gates"
  echo 'judge policy body' > "$HOME/tpl/policy.md"
  printf 'route head\n{{> rules/one.md}}\n' > "$HOME/tpl/route.md"; echo 'rule one body' > "$HOME/tpl/rules/one.md"
  echo 'ask body' > "$HOME/tpl/ask.md"; echo '{"type":"object","title":"verdict-schema"}' > "$HOME/tpl/verdict.schema.json"
  echo '{"kind":"fix"}' > "$HOME/gates/kinds.json"; echo '{"pool":1}' > "$HOME/gates/classes.json"
  export JUDGE_EVAL_GATE_FILES_PRO_CALLER="$HOME/gates/kinds.json:$HOME/gates/classes.json"
  printf '# the judge - decides things.\n#\n# Called by pro-caller.\n\nSCORE=ask-answers\nMODEL=m-judge\nPROMPT="%s"\nSCHEMA="%s"\nCALLER=pro-caller\nDELAY_RULES=fast@repo=0\nPRECEDENTS=7\n' \
    "$HOME/tpl/policy.md" "$HOME/tpl/verdict.schema.json" > "$AGENTCTL_CONF_DIR/the-judge.conf"
  printf '# the runner - two passes.\nSCORE=triage-untouched\nMODEL=m-run\nPROMPT="%s:%s"\n' "$HOME/tpl/route.md" "$HOME/tpl/ask.md" > "$AGENTCTL_CONF_DIR/the-runner.conf"
  mkdir -p "$HOME/callers"
  printf ': "${X_CMD:=agentctl-run --agent the-judge}"\nout=$($X_CMD -p "$prompt")\n' > "$HOME/callers/pro-caller"
  export JUDGE_EVAL_CALL_DIRS="$HOME/callers"
  printf 'NAME=pro-caller\nCOMMAND=x\nBUDGET_DAY_USD=5\nPRO_GATE_MAX=7\n' > "$AGENTCTL_CONF_DIR/pro-caller.conf"
  echo 'EFFECT=acts' > "$AGENTCTL_CONF_DIR/shepherd.conf"
}

@test "prompts --all: every lane with a SCORE or a PROMPT, each prompt in full with its gates" {
  prompts_fixture
  run "$JUDGE_EVAL" prompts --all
  assert_success
  assert_line '=== the-judge ==='
  assert_line '=== the-runner ==='
  refute_output --partial '=== shepherd ==='
  assert_line 'the judge - decides things.'
  assert_line 'model: m-judge'
  assert_line 'scored by: ask-answers'
  assert_line 'judge policy body'
  assert_output --partial "(sha $(git hash-object "$HOME/tpl/policy.md"))"
  assert_line --partial 'verdict-schema'
  assert_line 'DELAY_RULES="fast@repo=0"'
  assert_line 'PRECEDENTS="7"'
  assert_line --regexp '^JUDGE_HARD_STOPS="[^"]*external'
  # the second lane's two prompt files, the first with its include in place
  assert_line 'route head'
  assert_line 'rule one body'
  assert_line 'ask body'
  refute_output --partial '{{>'
  # the caller's settings are gates, its run mechanics are not
  assert_line 'PRO_GATE_MAX=7'
  refute_output --partial 'BUDGET_DAY_USD=5'
  assert_line '{"kind":"fix"}'
  assert_line '{"pool":1}'
}

@test "prompts <lane>: one lane, and an unknown one is refused with the lanes" {
  prompts_fixture
  run "$JUDGE_EVAL" prompts the-runner
  assert_success
  assert_line '=== the-runner ==='
  refute_output --partial '=== the-judge ==='
  run "$JUDGE_EVAL" prompts nope
  assert_failure 2
  assert_output --partial 'lanes: the-judge the-runner'
}

@test "prompts: a gate with a settings row prints the value in force, and an unreadable one fails the lane naming it" {
  prompts_fixture
  printf 'SCORE=ask-answers\nPROMPT="%s"\nPRECEDENTS=7\n' "$HOME/tpl/policy.md" > "$AGENTCTL_CONF_DIR/ask-judge.conf"; bars
  mkdir -p "$HOME/.agent/settings"
  sed -i "/^runner.ask-judge.PRECEDENTS|/d" "$SETTINGS_OVERRIDES"; echo "runner.ask-judge.PRECEDENTS|9|$(date +%s)||test" >> "$SETTINGS_OVERRIDES"
  run "$JUDGE_EVAL" prompts ask-judge
  assert_success
  assert_line 'PRECEDENTS="9"'
  sed -i "/^runner.ask-judge.PRECEDENTS|/d" "$SETTINGS_OVERRIDES"; echo "runner.ask-judge.PRECEDENTS|lots|$(date +%s)||test" >> "$SETTINGS_OVERRIDES"
  run --separate-stderr "$JUDGE_EVAL" prompts ask-judge
  assert_failure
  [[ "$stderr" == *runner.ask-judge.PRECEDENTS* ]] || fail "stderr: $stderr"
  refute_line --partial 'PRECEDENTS='
}

@test "prompts: a missing PROMPT file is an error and the other lanes still print (negative control)" {
  prompts_fixture
  rm "$HOME/tpl/ask.md"
  run --separate-stderr "$JUDGE_EVAL" prompts --all
  assert_failure 1
  assert_line '=== the-judge ==='
  assert_line '=== the-runner ==='
  assert_line 'route head'
  [[ "$stderr" == *"the-runner: PROMPT=$HOME/tpl/ask.md is not a readable file"* ]]
}

@test "prompts: a lane with no PROMPT is an error, not a skipped lane" {
  prompts_fixture
  echo 'SCORE=plan-dispatched' > "$AGENTCTL_CONF_DIR/bare.conf"
  run --separate-stderr "$JUDGE_EVAL" prompts --all
  assert_failure 1
  assert_line '=== bare ==='
  [[ "$stderr" == *"bare: its conf names no PROMPT"* ]]
}

@test "prompts: a runner conf that runs a command but sets no SCORE or PROMPT is no lane, and one that may set one is refused by name" {
  prompts_fixture
  printf '[ -d /opt/x ] && WORKDIR=/opt/x\nNOTE=$(echo ")")\n' > "$AGENTCTL_CONF_DIR/plain.conf"
  printf 'export SCORE=s OTHER\nNOTE=$(echo ")")\nPROMPT="%s"\n' "$HOME/tpl/ask.md" > "$AGENTCTL_CONF_DIR/exported.conf"
  run "$JUDGE_EVAL" prompts --all
  assert_success
  assert_line 'scored by: s'
  refute_output --partial '=== plain ==='
  # negative control: a command that may set the PROMPT fails the lane, never skips it
  printf '[ -d /opt/x ] && PROMPT=/opt/x\n' > "$AGENTCTL_CONF_DIR/plain.conf"
  run --separate-stderr "$JUDGE_EVAL" prompts --all
  assert_failure 1
  [[ "$stderr" == *"PROMPT in plain.conf cannot be read: line 1 is a command"* ]] || fail "stderr: $stderr"
}

@test "prompts: a lane lists the lines that call it, and the lines that run its command variable" {
  prompts_fixture
  run "$JUDGE_EVAL" prompts the-judge
  assert_success
  assert_line --partial 'callers/pro-caller:1:: "${X_CMD:=agentctl-run --agent the-judge}"'
  assert_line --partial 'callers/pro-caller:2:out=$($X_CMD -p "$prompt")'
  run "$JUDGE_EVAL" prompts the-runner
  assert_line '(none found)'
}

@test "prompts: a caller with no conf says so, and a wrapped gate value prints whole" {
  prompts_fixture
  printf 'SCORE=ask-answers\nPROMPT="%s"\nCALLER=a-script\nDELAY_RULES="a@repo=0\n  b@repo=0"\n' "$HOME/tpl/ask.md" > "$AGENTCTL_CONF_DIR/wrapped.conf"
  run "$JUDGE_EVAL" prompts wrapped
  assert_success
  assert_line 'no conf named a-script (it is a script)'
  assert_line --partial 'b@repo=0"'
}

# rc <days ago> <subject>: commit everything in the review fixture repo, dated that many days ago
rc() {
  local at; at="$(date -d "$1 days ago" -Iseconds)"
  git -C "$R" add -A && GIT_AUTHOR_DATE="$at" GIT_COMMITTER_DATE="$at" git -C "$R" -c user.name=t -c user.email=t@t commit -qm "$2"
}

# flag <pr> <file> <line>: /code-review's one finding on <file>:<line> of the checkout as it is now
flag() {
  (cd "$R" && printf '[{"file":"%s","line":%s,"category":"correctness","severity":"important","summary":"pr %s"}]' "$2" "$3" "$1" \
    | "$REPO_ROOT/.local/bin/review-findings" record --reviewer code-review --pr "$1")
}

# merge <pr> <days ago>: squash-merge branch p<pr> onto main then, and add the PR to the store
merge() {
  local head; head="$(git -C "$R" rev-parse "p$1")"
  git -C "$R" checkout -q main && git -C "$R" merge -q --squash "p$1" && rc "$2" "feat: pr $1"
  jq -cn --argjson n "$1" --arg h "$head" --arg m "$(git -C "$R" rev-parse HEAD)" --arg at "$(date -u -d "$2 days ago" +%FT%TZ)" \
    '{number: $n, branch: "p\($n)", state: "MERGED", created_at: $at, merged_at: $at, closed_at: $at, head_sha: $h, merge_sha: $m}' >> "$HOME/store.jsonl"
}

# review_fixture: a repo of squash-merged PRs and the commits after them, one /code-review finding
# on each PR, and the PR store (schedules-sync prs, canned). Every finding is on correctness.
#   PR 1: the flagged line changes on the PR before it merges: right.
#   PR 2: merged 32 days ago, its file renamed after and the line never fixed: wrong.
#   PR 3: its file moved, then a fix changes the flagged line: right; a second fix changes a line
#         PR 3 added that nothing flagged: a miss. A fix of a line added after the review, a fix
#         of another line in the flagged neighbourhood, and a fix that only renames, are no miss.
#   PR 4: still open; PR 5: merged a day ago and untouched: both pending.
review_fixture() {
  R="$HOME/rr"
  git init -q -b main "$R"
  git -C "$R" remote add origin https://github.com/o/r.git
  for f in a b c; do seq 1 20 | sed "s/^/$f /" > "$R/$f.sh"; done
  rc 40 "init"
  git -C "$R" checkout -qb p1 main; sed -i 's/^a 10$/a 10 bug/' "$R/a.sh"; rc 37 "feat: a"
  flag 1 a.sh 10
  sed -i 's/^a 10 bug$/a 10 ok/' "$R/a.sh"; rc 36 "review: a"; merge 1 35
  git -C "$R" checkout -qb p2 main; sed -i 's/^b 5$/b 5 new/' "$R/b.sh"; rc 33 "feat: b"
  flag 2 b.sh 5; merge 2 32
  git -C "$R" mv b.sh bb.sh; rc 31 "refactor: rename b"
  git -C "$R" checkout -qb p3 main; sed -i 's/^c 5$/c 5 new/; s/^c 10$/c 10 new/; s/^c 12$/c 12 new/; s/^c 15$/c 15 new/' "$R/c.sh"; rc 31 "feat: c"
  flag 3 c.sh 10
  sed -i 's/^c 17$/c 17 late/' "$R/c.sh"; rc 31 "feat: c 17, after the review"; merge 3 30
  mkdir "$R/d"; git -C "$R" mv c.sh d/c.sh; rc 29 "chore: move c"
  sed -i 's/^c 10 new$/c 10 fixed/' "$R/d/c.sh"; rc 28 "fix: c 10"
  sed -i 's/^c 15 new$/c 15 fixed/' "$R/d/c.sh"; rc 27 "fix(c): c 15"
  sed -i 's/^c 12 new$/c 12 fixed/' "$R/d/c.sh"; rc 27 "fix: c 12, in the flagged lines"
  sed -i 's/^c 17 late$/c 17 fixed/' "$R/d/c.sh"; rc 26 "fix: c 17"
  git -C "$R" mv d/c.sh d/cc.sh; rc 25 "fix: name c"
  git -C "$R" checkout -qb p4 main; sed -i 's/^a 3$/a 3 new/' "$R/a.sh"; rc 2 "feat: a 3"
  flag 4 a.sh 3
  jq -cn '{number: 4, branch: "p4", state: "OPEN", created_at: "2026-01-01T00:00:00Z"}' >> "$HOME/store.jsonl"
  git -C "$R" checkout -qb p5 main; sed -i 's/^a 18$/a 18 new/' "$R/a.sh"; rc 2 "feat: a 18"
  flag 5 a.sh 18; merge 5 1
  git -C "$R" update-ref refs/remotes/origin/main main
  printf '#!/usr/bin/env bash\njq -sc . "%s"\n' "$HOME/store.jsonl" > "$SANDBOX/bin/schedules-sync"
  chmod +x "$SANDBOX/bin/schedules-sync"
}

@test "review-fixed: each finding is right, wrong or pending by what git did to its lines, and an unflagged fix is a miss" {
  review_fixture
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  run -0 jq -c 'map([(.id | sub(" .*"; "")), .outcome, .rule, (.human | sub(" [(].*"; ""))]) | sort' <<<"$output"
  assert_output '[["o/r#1","tp","correctness","changed before merge"],["o/r#2","fp","correctness","untouched in the window"],["o/r#3","fn","unflagged","fix after merge"],["o/r#3","tp","correctness","fix after merge"],["o/r#4","pending","correctness",""],["o/r#5","pending","correctness",""]]'
  # The miss is the c 15 fix, the hit the c 10 one, each named by its commit.
  assert_equal "$(jq -r '.[] | select(.outcome == "fn") | .question' <<<"$("$REPO_ROOT/.local/bin/review-findings" label)")" 'fix(c): c 15'
}

@test "kpi: a null names a source that did not read and counts the findings left unread, never a bare no (ar-10952)" {
  review_fixture
  local stub="$SANDBOX/bin/review-stub" real="$REPO_ROOT/.local/bin/review-findings"
  why() { jq -r --arg k "$1" '.[$k].why["28d"]' <<<"$output"; }
  # Every PR store read failed: the five findings are unread, not absent.
  printf '#!/usr/bin/env bash\n"%s" "$1" | if [ "$1" = label ]; then jq -c '"'"'map(select(.outcome != "fn") | .outcome = "unscorable" | .unscorable = "unread: PR store")'"'"'; else cat; fi\n' "$real" > "$stub"
  chmod +x "$stub"
  JUDGE_EVAL_REVIEW_CMD="$stub" run -0 --separate-stderr "$JUDGE_EVAL" kpi --json
  assert_equal "$(why review_precision)" "unread: 5 findings or clean reviews in git or the PR store; no scored findings"
  assert_equal "$(why runner_score_ask_sweep)" "no scored runs"
  # The clone is gone, or lacks the merge commits: git gave no answer, so those findings are unread too.
  local kept="$REVIEW_FINDINGS"
  export REVIEW_FINDINGS="$HOME/noclone.jsonl"
  jq -c '.root = "/no/such/clone"' "$kept" > "$REVIEW_FINDINGS"
  run -0 --separate-stderr "$JUDGE_EVAL" kpi --json
  assert_equal "$(why review_precision)" "unread: 5 findings or clean reviews in git or the PR store; no scored findings"
  export REVIEW_FINDINGS="$kept"
  # The labeller and the queue both fail: each leads the reason of the KPIs that read it, and of no other.
  printf '#!/usr/bin/env bash\n[ "$1" = lanes ] && exec "%s" lanes\nexit 1\n' "$real" > "$stub"
  JUDGE_EVAL_REVIEW_CMD="$stub" JUDGE_EVAL_QUEUE_CMD=false run -0 --separate-stderr "$JUDGE_EVAL" kpi --json
  assert_equal "$(why review_precision)" "unread: review labels; no scored findings"
  assert_equal "$(why runner_score_ask_sweep)" "unread: queue; no scored runs"
  # A fleet peer that does not answer leads the ask KPIs' reason; a torn call line is skipped with a
  # warning (the store's read), so it is no unread source and leads no reason.
  echo '{torn' > "$AGENTCTL_CALLS"
  JUDGE_EVAL_PEERS='echo box-b' JUDGE_EVAL_PEER_RUN=false run -0 --separate-stderr "$JUDGE_EVAL" kpi --json
  assert_equal "$(why ask_answered_pct)" "unread: peer calls (box-b); no judged ask"
  assert_equal "$(why runner_score_ask_sweep)" "no scored runs"
  [[ "$stderr" == *"are not JSON objects, so they were skipped"* ]]
}

@test "review-fixed: a run scoring no review lane never reads the review rows (inbox-triage --json took 32s of label, ar-10248)" {
  local stub="$SANDBOX/bin/review-stub"
  printf '#!/usr/bin/env bash\ncase "$1" in lanes) echo code-review ;; label) echo called >> "%s"; echo "[]" ;; esac\n' "$HOME/label.log" > "$stub"
  chmod +x "$stub"
  export JUDGE_EVAL_REVIEW_CMD="$stub"
  run -0 "$JUDGE_EVAL" inbox-triage --json
  assert_equal "$(jq -r '.agents | map(.agent) | join(" ")' <<<"$output")" inbox-triage
  [ ! -e "$HOME/label.log" ]
  run -0 "$JUDGE_EVAL" code-review --json
  assert_equal "$(cat "$HOME/label.log")" called
  rm -f "$HOME/label.log"
  run -0 "$JUDGE_EVAL" --all --json
  assert_equal "$(cat "$HOME/label.log")" called
}

# rf_label <python>: review-findings label over the fixture after <python> ran with the module as m
# (to make a git read fail or run out of time), as [id, outcome, unscorable] sorted.
rf_label() {
  timeout 60 python3 - "$REPO_ROOT/.local/bin/review-findings" <<PY | jq -c 'map([(.id | sub(" .*"; "")), .outcome, .unscorable]) | sort'
import importlib.machinery, importlib.util, json, sys, time
loader = importlib.machinery.SourceFileLoader("rf", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("rf", loader))
loader.exec_module(m)
$1
print(json.dumps(m.label(time.time())))
PY
}

@test "review-fixed: a review with no findings still has its misses, and a reviewer's own flagged lines are no miss" {
  review_fixture
  # code-review's c 10 neighbourhood holds c 12, so the c 12 fix is not its miss.
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  run -0 jq -c '[.[] | select(.outcome == "fn") | [.agent, .question]] | sort' <<<"$output"
  assert_output '[["code-review","fix(c): c 15"]]'
  # kb-reviewer read PR 3 at its last head and flagged nothing, in a record with no finding on this
  # clone: every fix of a line the PR added is its miss, the c 12 fix among them.
  export REVIEW_FINDINGS="$HOME/clean.jsonl"
  git -C "$R" checkout -q p3
  (cd "$R" && echo '[]' | "$REPO_ROOT/.local/bin/review-findings" record --reviewer kb-reviewer --pr 3)
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  run -0 jq -c '[.[] | [.agent, .outcome, .question]] | sort' <<<"$output"
  assert_output '[["kb-reviewer","fn","fix(c): c 15"],["kb-reviewer","fn","fix: c 10"],["kb-reviewer","fn","fix: c 12, in the flagged lines"],["kb-reviewer","fn","fix: c 17"]]'
}

@test "review-fixed: a neighbourhood rewritten by a commit that is no fix is unscorable, never untouched" {
  review_fixture
  git -C "$R" checkout -q main
  sed -i 's/^b 5 new$/b 5 rewritten/' "$R/bb.sh"; rc 20 "refactor: b"
  git -C "$R" update-ref refs/remotes/origin/main main
  run -0 rf_label ''
  assert_line --partial '["o/r#2","unscorable","rewritten by '
  refute_output --partial '"fp"'
}

@test "review-fixed: a git read that fails or runs out of time is unscorable, never right or wrong" {
  review_fixture
  # The default branch's log runs out of time: every merged PR's findings are unscorable, and no miss is read.
  run -0 rf_label '
b = m.bounded
def slow(cmd, *a, **k):
    if "log" in cmd and k.get("strict"):
        raise m.Unknown("git ran out of time")
    return b(cmd, *a, **k)
m.bounded = slow'
  assert_output '[["o/r#1","unscorable","unread: git ran out of time"],["o/r#2","unscorable","unread: git ran out of time"],["o/r#3","unscorable","unread: git ran out of time"],["o/r#4","pending",null],["o/r#5","unscorable","unread: git ran out of time"]]'
  # git show fails on a file the tree has: PR 1's finding was right only because its neighbourhood read as gone.
  run -0 rf_label '
b = m.bounded
m.bounded = lambda cmd, *a, **k: None if "show" in cmd else b(cmd, *a, **k)'
  assert_line --partial '["o/r#1","unscorable","unread: git show failed"]'
  refute_output --partial '"tp"'
  # A finding unscorable on its own reads still shields the lines it flagged: the c 10 and c 12 fixes
  # are no miss of code-review, though its c 10 finding was not scored.
  run -0 rf_label '
def lost(*a, **k):
    raise m.Unknown("git ran out of time")
m.label_finding = lost'
  assert_line --partial '"fn",null]'
  run -0 jq -c '[.[] | select(.[1] == "fn")] | length' <<<"$output"
  assert_output 1
  # Flagged lines that cannot be read leave the reviewer's misses unknown, so its findings are not scored either.
  run -0 rf_label '
def lost(*a, **k):
    raise m.Unknown("git ran out of time")
m.flagged_text = lost'
  refute_output --partial '"fn"'
  refute_output --partial '"tp"'
  assert_line --partial '["o/r#3","unscorable","unread: misses: flagged lines: git ran out of time"]'
  # The hook's deadline, long past by the time a label run imports the module, is not label's: it has its own.
  run -0 rf_label 'm._DEADLINE = time.monotonic() - 1'
  assert_line --partial '["o/r#1","tp",null]'
  # Out of time from the start: the PR store is not even read.
  run -0 rf_label 'm.LABEL_S = 0'
  assert_output '[["o/r#1","unscorable","unread: PR store"],["o/r#2","unscorable","unread: PR store"],["o/r#3","unscorable","unread: PR store"],["o/r#4","unscorable","unread: PR store"],["o/r#5","unscorable","unread: PR store"]]'
}

@test "review-fixed: a deleted file's lines are gone, and label refuses a --now that is not an epoch" {
  review_fixture
  run -0 timeout 20 python3 - "$REPO_ROOT/.local/bin/review-findings" "$R" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("rf", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("rf", loader))
loader.exec_module(m)
r = m.Repo(sys.argv[2])
assert r.show("main", "gone.sh") == ""
assert r.show("main", "a.sh").startswith("a 1\n")
try:
    m.Repo(sys.argv[2] + "/no-such-dir").show("main", "a.sh")
    raise SystemExit("a failed git read was taken for a deleted file")
except m.Unknown:
    pass
PY
  run -2 "$REPO_ROOT/.local/bin/review-findings" label --now soon
  assert_output --partial 'usage: review-findings label'
  run -2 "$REPO_ROOT/.local/bin/review-findings" label --now
}

@test "review-fixed: Fixes, Fixed, hotfix and bugfix subjects are fixes, and a PR the review named that the store lacks says so" {
  run -0 timeout 20 python3 - "$REPO_ROOT/.local/bin/review-findings" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("rf", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("rf", loader))
loader.exec_module(m)
for s in ("fix: a", "fix(x): a", "Fixes #12", "fixed the thing", "Fixing x", "hotfix: a", "bugfix: a", 'Revert "x"', "revert: x", "reverts a"):
    assert m.FIX_SUBJECT.search(s), s
for s in ("fixture: a", "prefix: a", "feat: fix a", "reverting soon"):
    assert not m.FIX_SUBJECT.search(s), s
PY
  review_fixture
  export REVIEW_FINDINGS="$HOME/clean.jsonl"
  git -C "$R" checkout -q p3
  (cd "$R" && printf '[{"file":"c.sh","line":10}]' | "$REPO_ROOT/.local/bin/review-findings" record --pr 99)
  run -0 "$REPO_ROOT/.local/bin/review-findings" label --now "$(( $(date +%s) + 30 * 86400 ))"
  run -0 jq -c 'map(.unscorable)' <<<"$output"
  assert_output '["PR #99 not in the PR store"]'
}

@test "review-fixed: a review head the clone lacks leaves the review's misses unread, never every merged line a miss" {
  review_fixture
  jq -c --arg z "$(printf '%040d' 0)" 'if .pr == 3 then .head = $z else . end' "$REVIEW_FINDINGS" > "$HOME/f.tmp"
  mv "$HOME/f.tmp" "$REVIEW_FINDINGS"
  run -0 "$REPO_ROOT/.local/bin/review-findings" label --now "$(date +%s)"
  run -0 jq -c '[.[] | select(.id | startswith("o/r#3")) | [.outcome, .unscorable]]' <<<"$output"
  assert_output '[["unscorable","unread: misses: review head not in the clone"]]'
}

@test "review-fixed: a review with no findings whose misses did not read is unread, never a reviewer with nothing to score (ar-10952)" {
  review_fixture
  export REVIEW_FINDINGS="$HOME/clean.jsonl"
  local got='map([(.id | sub(" .*"; "")), .agent, .outcome, .unscorable])' z
  git -C "$R" checkout -q p3
  (cd "$R" && echo '[]' | "$REPO_ROOT/.local/bin/review-findings" record --reviewer kb-reviewer --pr 3)
  cp "$REVIEW_FINDINGS" "$HOME/kept.jsonl"
  # negative control: every read good, its misses alone are rows
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert_equal "$(jq -c 'map(.outcome) | unique' <<<"$output")" '["fn"]'
  z="$(printf '%040d' 0)"
  jq -c --arg z "$z" '.head = $z' "$HOME/kept.jsonl" > "$REVIEW_FINDINGS"
  rm "$HOME/.cache/review-findings/label.json"   # the good read above kept its verdict
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert_equal "$(jq -c "$got" <<<"$output")" '[["o/r#3","kb-reviewer","unscorable","unread: misses: review head not in the clone"]]'
  run -0 --separate-stderr "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -r '.review_recall.why["28d"]' <<<"$output")" "unread: 1 findings or clean reviews in git or the PR store; no scored fixes"
  # negative control: a review recorded with no head, or no checkout, has no read that could fail
  local k
  for k in head root; do
    jq -c --arg k "$k" '.[$k] = ""' "$HOME/kept.jsonl" > "$REVIEW_FINDINGS"
    run -0 "$REPO_ROOT/.local/bin/review-findings" label
    assert_output '[]'
  done
  # a finding recorded with no checkout is not scored, and no read of it failed
  jq -c '.root = "", (. + {kind: "finding", root: "", file: "a.sh", line: 1, summary: "x"})' "$HOME/kept.jsonl" > "$REVIEW_FINDINGS"
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert_equal "$(jq -c 'map([.outcome, .unscorable])' <<<"$output")" '[["unscorable","recorded with no checkout"]]'
  jq -c '.root = "/no/such/clone"' "$HOME/kept.jsonl" > "$REVIEW_FINDINGS"
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert_equal "$(jq -c "$got" <<<"$output")" '[["o/r#3","kb-reviewer","unscorable","unread: no clone of the repo"]]'
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/schedules-sync"
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert_equal "$(jq -c "$got" <<<"$output")" '[["o/r#3","kb-reviewer","unscorable","unread: PR store"]]'
}

@test "review-fixed: a fix of a merged brace is no miss, and a working-tree review's flagged lines are found by their hash" {
  review_fixture
  # PR 6 adds a 6 and a brace under it; its finding is fixed, then a fix deletes only the brace.
  git -C "$R" checkout -qb p6 main; sed -i 's/^a 6$/a 6 new\n}/' "$R/a.sh"; rc 24 "feat: a 6"
  flag 6 a.sh 6; merge 6 23
  sed -i 's/^a 6 new$/a 6 ok/' "$R/a.sh"; rc 22 "fix: a 6"
  sed -i '/^}$/d' "$R/a.sh"; rc 21 "fix: a 6 brace"
  # PR 7 is reviewed with 8 lines above its change not yet committed: the finding's line 13 is
  # f 5 new, line 5 at the head. Its neighbourhood holds f 7 new, so the f 7 fix is no miss.
  seq 1 20 | sed 's/^/f /' > "$R/f.sh"; rc 20 "chore: f"
  git -C "$R" checkout -qb p7 main; sed -i 's/^f 5$/f 5 new/; s/^f 7$/f 7 new/' "$R/f.sh"; rc 19 "feat: f"
  { seq 1 8 | sed 's/^/head /'; cat "$R/f.sh"; } > "$HOME/f.tmp" && mv "$HOME/f.tmp" "$R/f.sh"
  flag 7 f.sh 13; rc 19 "feat: f header"; merge 7 18
  sed -i 's/^f 5 new$/f 5 ok/' "$R/f.sh"; rc 17 "fix: f 5"
  sed -i 's/^f 7 new$/f 7 ok/' "$R/f.sh"; rc 16 "fix: f 7, in the flagged lines"
  git -C "$R" update-ref refs/remotes/origin/main main
  run -0 "$REPO_ROOT/.local/bin/review-findings" label --now "$(date +%s)"
  run -0 jq -c '[.[] | select(.id | test("#[67] ")) | [(.id | sub(" .*"; "")), .outcome]] | sort' <<<"$output"
  assert_output '[["o/r#6","tp"],["o/r#7","tp"]]'
}

@test "review-fixed: label keeps a merged PR's verdicts once its window closed, and reads it again for a new review" {
  review_fixture
  run -0 "$REPO_ROOT/.local/bin/review-findings" label
  assert [ -s "$HOME/.cache/review-findings/label.json" ]
  # git now fails on every read: PRs 1 to 3 come from the cache, PR 5 (in its window) is read again
  # and is unscorable (the default-branch lookup fails first).
  broke='
def broke(cmd, *a, **k):
    if k.get("strict"):
        raise m.Unknown("git broke")
    return None
m.bounded = broke'
  run -0 rf_label "$broke"
  assert_output '[["o/r#1","tp",null],["o/r#2","fp",null],["o/r#3","fn",null],["o/r#3","tp",null],["o/r#4","pending",null],["o/r#5","unscorable","unread: no default branch ref in the clone"]]'
  # A second review of PR 3 changes what its verdicts are of, so it is read again, and git still fails.
  git -C "$R" checkout -q p3
  (cd "$R" && echo '[]' | "$REPO_ROOT/.local/bin/review-findings" record --reviewer kb-reviewer --pr 3)
  run -0 rf_label "$broke"
  assert_output --partial '["o/r#1","tp",null]'
  assert_output --partial '["o/r#3","unscorable",'
  refute_output --partial '"fn"'
}

@test "review-fixed: judge-eval scores each reviewer as a lane, precision next to recall" {
  review_fixture
  run -0 "$JUDGE_EVAL" code-review --json
  run -0 jq -c '.agents[0] | [.score, .total.verdicts, .total.tp, .total.fp, .total.fn, .total.pending, .total.coverage, .total.precision, .total.recall,
    .total.false_defer_pct, (.rules | map([.rule, .recall]))]' <<<"$output"
  assert_output '["review-fixed",6,2,1,1,2,100,66.7,66.7,null,[["correctness",null],["unflagged",null]]]'
  run -0 "$JUDGE_EVAL" code-review
  assert_line 'code-review  reviewer'
  assert_line --partial 'precision [95%] recall f-defer'
  # scored counts the miss: 2 right, 1 wrong, 1 missed.
  assert_line --regexp '^  all +6 +0 +100% +4 +66.7% \[[0-9.]+-[0-9.]+\] +66.7% +- '
  refute_output --partial 'shadow'
  # Under 10 scored findings the pooled KPIs stay unset.
  run -0 "$JUDGE_EVAL" kpi --json
  assert_equal "$(jq -c '[.review_precision["28d"], .review_recall["28d"]]' <<<"$output")" '[null,null]'
}

# held_run: start `judge-eval --json` in its own session under TMPDIR=$SANDBOX/scratch, held at its queue read,
# its eval dir made; sets $pid, the session's leader. Waits for whichever comes first, the stub saying held or
# judge-eval exiting, so a run that dies before the read (a stale agent-ask build: "no op setting") fails here
# with its stderr instead of blocking forever on the fifo's open.
held_run() {
  mkdir -p "$SANDBOX/scratch"
  mkfifo "$SANDBOX/held" "$SANDBOX/go"
  printf '#!/usr/bin/env bash\necho held > "%s"\nread -r _ < "%s"\n' "$SANDBOX/held" "$SANDBOX/go" > "$SANDBOX/bin/queue-stub"
  TMPDIR="$SANDBOX/scratch" setsid "$JUDGE_EVAL" --json >/dev/null 2>"$SANDBOX/held.err" &
  pid=$!
  { read -r _ < "$SANDBOX/held"; } 3>&- &
  local reader=$!
  wait -n "$pid" "$reader" || true
  if ! kill -0 "$pid" 2>/dev/null; then
    kill "$reader" 2>/dev/null; wait "$reader" 2>/dev/null || true
    fail "judge-eval exited before its queue read: $(cat "$SANDBOX/held.err")"
  fi
}

@test "a run killed by TERM mid-read leaves no scratch dir (ar-10138: killed runs' eval dirs stayed in /tmp)" {
  local pid
  held_run
  run ls -A "$SANDBOX/scratch"
  refute_output ''
  kill -TERM -- "-$pid"
  wait "$pid" || true
  run ls -A "$SANDBOX/scratch"
  assert_output ''
}

@test "a run removes the scratch of a run KILLed mid-read, and keeps a live run's (ar-10035: KILLed runs filled tmpfs)" {
  local pid
  held_run
  kill -KILL -- "-$pid"
  wait "$pid" || true
  # A live run's dir, named as judge-eval names its own: this shell's pid is running.
  mkdir "$SANDBOX/scratch/judge-eval.$$.live"
  run ls -A "$SANDBOX/scratch"
  assert_line --regexp "^judge-eval\.$pid\."
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$QUEUE" > "$SANDBOX/bin/queue-stub"
  TMPDIR="$SANDBOX/scratch" run -0 "$JUDGE_EVAL" --json
  run ls -A "$SANDBOX/scratch"
  assert_output "judge-eval.$$.live"
}
