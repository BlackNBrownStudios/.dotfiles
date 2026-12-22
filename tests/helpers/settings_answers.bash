# shellcheck shell=bash
# The settings answers fixture, tests/fixtures/settings-answers.jsonl: one JSON line per call, {call, env,
# stdin, rc, out, err, files}, against the fixture registry, the runner confs seed_runner_confs stubs and the
# overrides settings_answers_seed writes. A call is an `agent-core settings` verb and its args, or `eval` and a
# line of bash as a caller writes it (a hook's fail-closed hook-mode, a script's `eval` of the shell verb). The
# answers were recorded from the bash body of the old lib/settings.sh before it moved to Rust (P170, ar-10660;
# its wrappers deleted by P187), so the Rust reader is held to the bash one call by call:
# tests/unit/settings_answers.bats replays each line.
# SETTINGS_ANSWERS_RECORD=1 on that file rewrites the answers from the calls; a change of an answer is then a
# reviewed diff of the fixture, never a silent one.

# settings_answers_seed: the overrides every call reads (the clock is SETTINGS_NOW, 1800000000): a stale
# standing override, a window in force over a standing one, an ended and an upcoming window, a bad row, two
# orphans, a locked key's row, and live rows of the json, opts, yaml, kpi, runner and hook confs; and the
# KPI bars file with a burn-down bar.
settings_answers_seed() {
  cat > "$SETTINGS_OVERRIDES" <<'EOF'
pace.BURN_OVER_PCT|50|1700000000||test
pace.WAKE_SETTLE_MIN|4|0||test
pace.WAKE_SETTLE_MIN|5|1799996400|1800003600|hand
pace.RESERVE_PCT|9|1799992800|1799996400|hand
pace.PACE_SLACK_PCT|7|1800003600|1800007200|hand
dispatch.HOST_MEM_MIN_PCT|junk|0||test
gone.KEY|1|1790000000||test
gone.OLD|2|0|1799990000|test
kpi.intake_stopped_max|9|0||test
runner.fleet-promote.ENABLED|no|0||test
runner.inbox-plan.INBOX_PLAN_MAX|3|0||test
model.PROMOTE_BARS|x|0||test
classes.window_days|30|0||test
classes.bug.share|40|0||test
classes.on|false|0||test
kinds.fix.enabled|false|0||test
hook.release-guard.MODE|report|0||test
source.codex.reserve|12.5|0||test
model.TRIAL_SHARE.opus|5|0||test
EOF
  # a runner the registry does not list: its switch needs the conf alone
  printf 'NAME=fleet-promote\n' > "$AGENTCTL_CONF_DIR/fleet-promote.conf"
  printf '# bars\nintake_stopped_max=30\n\nci_red_per_pr_max=10 -2/week from 2026-12-01\nbuzzes_per_day_max=15\nchurn_filed_per_closed_max=40 -50/week from 2020-01-01\n' > "$SANDBOX/kpi-bars"
  printf '# the runner\n# is off\nENABLED="no"\nNAME=x\n' > "$SANDBOX/off.conf"
}

# settings_answer_of LINE -> LINE with its answer: its call run as `agent-core settings --as settings-answers`
# (the prefix of each stderr line), an eval call in a fresh bash, its env set and its stdin fed, with the history and hook
# report files it wrote; <repo> and <sandbox> in its args are those paths, and paths under HOME, the sandbox and the repo written as <home>, <sandbox> and <repo>.
# A json overlay's document is held as compact JSON in its key order, which callers read (fleet-dispatch's
# `workers` ranks by it), so a reader that sorts the keys fails here.
settings_answer_of() {
  local line=$1 dir=$BATS_TEST_TMPDIR/answer rc=0 out err files f
  mkdir -p "$dir"
  rm -f "$SETTINGS_HISTORY" "$SETTINGS_HOOK_REPORT"
  local -a call envs
  mapfile -t call < <(jq -r '.call[]' <<< "$line")
  mapfile -t envs < <(jq -r '.env // {} | to_entries[] | "\(.key)=\(.value)"' <<< "$line")
  call=("${call[@]//<repo>/$REPO_ROOT}"); call=("${call[@]//<sandbox>/$SANDBOX}")
  jq -j '.stdin // ""' <<< "$line" > "$dir/in"
  if [[ "${call[0]}" == eval ]]; then call=(bash -c "${call[1]}"); else call=(agent-core settings --as settings-answers "${call[@]}"); fi
  env "${envs[@]}" bash -c '"$@"; rc=$?; printf x; exit $rc' settings-answers "${call[@]}" < "$dir/in" > "$dir/out" 2> "$dir/err" || rc=$?
  out=$(cat "$dir/out"); out=${out%x}
  err=$(cat "$dir/err")
  files=""
  for f in "$SETTINGS_HISTORY" "$SETTINGS_HOOK_REPORT"; do [[ ! -e "$f" ]] || files+="${f##*/}: $(cat "$f")"$'\n'; done
  # bounded: rc is one exit code
  jq -c --argjson rc "$rc" --arg out "$out" --arg err "$err" --arg files "$files" \
    --arg home "$HOME" --arg sb "$SANDBOX" --arg repo "$REPO_ROOT" '
    def settings_answer_json($f; $rc):
      if $f == "json-overlay" and $rc == 0
      then fromjson | tojson
      else . end;
    # a whole path only: CI mounts the repo at /work, which workers.json starts with
    def esc: gsub("(?<c>[.\\[\\](){}*+?^$|\\\\])"; "\\\(.c)");
    def named($p; $t): gsub(($p | esc) + "(?![A-Za-z0-9_-])"; $t);
    def norm: named($home; "<home>") | named($sb; "<sandbox>") | named($repo; "<repo>");
    .call[0] as $f | {call, env, stdin} | with_entries(select(.value != null))
    + {rc: $rc, out: ($out | norm | settings_answer_json($f; $rc)), err: ($err | norm), files: ($files | norm)}' <<< "$line"
}
