# shellcheck shell=bash
# The setup and helpers every tests/integ/agent_ask/*.bats loads (the file was one monolith, agent_ask.bats, before ar-6688).
# agent-ask: the human<->agent ask queue. The cockpit's attention badges are driven by `agent-ask count`, so the
# TSV shape and the pending/answered lifecycle are a real contract, not an implementation detail.

setup() {
  bats_require_minimum_version 1.5.0
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  # the board agent-ask batch reads for #ask/<id> gates: empty unless a test writes rows (a missing one reads unreadable)
  printf '{"rows":[]}\n' > "$NOTES_FIXTURE/board.json"
  # the judge's precedents cap is the setting runner.ask-judge.PRECEDENTS; its default is this line
  agent_conf_set ask-judge PRECEDENTS 30
}

# judge_off: an overrides file with the judge switched off, so one command runs unjudged while the test
# has the judge on: SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post ...
judge_off() { printf 'runner.ask-judge.ENABLED|no|0||test\n' > "$BATS_TEST_TMPDIR/judge-off"; printf '%s' "$BATS_TEST_TMPDIR/judge-off"; }

post() { "$AGENT_ASK" post --project "${1:-demo}" "${2:-is this a question?}"; }

# days_ahead <utc stamp>: whole days from now to the stamp, rounded.
days_ahead() { echo $(( ($(date -d "$1" +%s) - $(date +%s) + 43200) / 86400 )); }

# park_ask <id> [date offset]: the ask parked until then, as agent-web's Park button leaves it (no
# agent-ask verb parks one): parked_until set, any system park's parked_by dropped.
park_ask() {
  local f; f="$(ask_file "$1")"
  sed -i '/^parked_until:/d;/^parked_by:/d' "$f"
  printf 'parked_until: %s\n' "$(date -u -d "${2:-+7 days}" +%Y-%m-%dT%H:%M:%SZ)" >> "$f"
}

# queue_stub: AGENT_ASK_QUEUE_CMD as a logging agent-queue: no live item records a session (mine
# fails, unless AQ_MINE names one), an add prints its slug running (AQ_REFUSE: it files nothing), a show
# prints state AQ_SHOW, tags AQ_TAGS, after AQ_AFTER and row AQ_ROW (no AQ_SHOW: it fails), a move fails under
# AQ_MOVE_FAIL, ask-holds prints AQ_HOLDS (slug TAB ask id TAB options lines), and any other call
# succeeds silent.
queue_stub() {
  # agent-ask runs the command unquoted, so the stub lives outside the sandbox (its path has a space).
  cat >"$BATS_TEST_TMPDIR/aq-stub" <<'STUB'
#!/usr/bin/env bash
printf 'agent-queue %s | sid=%s item=%s\n' "$*" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}" >>"$NOTES_FIXTURE/calls.log"
case "$1" in
  mine) [ -n "${AQ_MINE:-}" ] && { echo "$AQ_MINE"; exit 0; }; exit 1 ;;
  add) [ -z "${AQ_REFUSE:-}" ] || exit 1
       while [ $# -gt 0 ]; do [ "$1" = --slug ] && { echo "running $2 -> running/$2.md"; exit 0; }; shift; done; exit 1 ;;
  list) echo '[]' ;;
  show) [ -n "${AQ_SHOW:-}" ] || exit 1
        printf '{"state":"%s","tags":"%s","after":"%s"%s}\n' "$AQ_SHOW" "${AQ_TAGS:-}" "${AQ_AFTER:-}" "${AQ_ROW:+,\"row\":\"$AQ_ROW\"}" ;;
  move) [ -z "${AQ_MOVE_FAIL:-}" ] || exit 3 ;;
  ask-holds) printf '%s' "${AQ_HOLDS:-}" ;;
esac
exit 0
STUB
  chmod +x "$BATS_TEST_TMPDIR/aq-stub"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq-stub"
}

ask_file() { find "$HOME/.agent/asks" -name "$1.md"; }

# An attended session relays the human's answer with proof: its own transcript (agent-panel human,
# stubbed from a fixture by the tests, tested on real lines in agent-core), never the agent's say-so.
relay_fixture() { # <kind> <text> <shown>
  mkdir -p "$HOME/.claude/projects/p"; : > "$HOME/.claude/projects/p/sid-r.jsonl"
  jq -nc --arg k "$1" --arg t "$2" --arg s "$3" '{at:"2026-11-24T10:00:00Z",kind:$k,text:$t,shown:$s}' > "$NOTES_FIXTURE/agent-panel.human"
}

# aged <id> <date offset>: the ask was posted that long ago.
aged() { sed -i "s/^created: .*/created: $(date -d "$2" +%Y-%m-%dT%H:%M:%S%z)/" "$(ask_file "$1")"; }

registry() {
  mkdir -p "$HOME/.config/shared-hooks"
  ln -sf "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/project-name.sh"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  printf '%s\n' '{"paths":{"/r/big":"big-platform"},
    "trackers":{"_comment":"x","notes-cockpit":{"repo":"dotfiles"},"big-platform":{"names":["monorepo"]},
      "shop":{"repo":"big-platform","path":"apps/shop"}}}' > "$PROJECT_MAP_FILE"
}

# fake_judge <json>: a judge command that prints <json>, as agentctl-run prints a schema reply, and logs its prompt.
# Outside the sandbox dir: its path has a space, and the judge command is a word list.
# score <what> [answer] [reason]: a schema reply whose criteria derive <what>. `not-<id>` takes a
# needed criterion away, a criterion id sets it, and anything else is the ask's type, which an
# answerable verdict names. SCORE_TYPE sets the type beside a criterion, SCORE_LEVEL the impact (self).
score() {
  jq -cn --arg c "$1" --arg a "${2:-}" --arg r "${3:-x}" --arg t "${SCORE_TYPE:-ship_deploy}" --arg l "${SCORE_LEVEL:-self}" '
    ["knowledge", "external", "taste", "unclear-ask", "against-precedent", "fleet-scope", "ci-capacity", "takes-away", "reversible", "grounded"] as $ids
    | {decision: "d", impact: {evidence: "q impact", level: $l}}
    + ({knowledge: 0, external: 0, taste: 0, "unclear-ask": 0, "against-precedent": 0, "fleet-scope": 0, "ci-capacity": 0, "takes-away": 0, reversible: 1, grounded: 1}
       | with_entries(.value = {evidence: (if .value == 1 then "q \(.key)" else "" end), met: (.value == 1)}))
    | if ($c | startswith("not-")) then .[$c[4:]] = {evidence: "q not", met: false}
      elif ($ids | index($c)) then .[$c] = {evidence: "q \($c)", met: true} else . end
    | {type: (if ($ids | index($c)) or ($c | startswith("not-")) then $t else $c end), decisions: [.], reason: $r, answer: $a}'
}

fake_judge() {
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
printf '%s\n' "\$AGENTCTL_CALL_ID" > "$BATS_TEST_TMPDIR/judge.id"
printf '%s\n' '$1'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  sandbox_runner_on ask-judge   # a fake judge models a judge that is on; a test of the off judge switches it off after
}

# the_ask [project]: the path of the one ask file a test posted.
the_ask() { find "$HOME/.agent/asks/${1:-demo}" -name '*.md'; }

# live_post <claude_session> <question>: a post from that Claude session, the way an agent asks.
live_post() {
  CLAUDE_CODE_SESSION_ID="$1" "$AGENT_ASK" post --project demo \
    --options 'fix=fix the test in its own PR|wait=park until the row is fixed' --recommend fix --context "$2 is the case under test" "$2"
}

# due <id>: its wait has passed.
due() { sed -i 's/^assume_at: .*/assume_at: 2026-01-01T00:00:00+0000/' "$(ask_file "$1")"; }

# sheet_row <ask id> <project> <question> [mark]: the run( row a routed ask filed, as notes wrote it on the
# project's lab sheet (the notes stub writes none). mark is ' ' (open, the default) or x (closed).
sheet_row() {
  local dir="$HOME/.notes/lab/projects/current/$2"
  mkdir -p "$dir"
  printf '%s\n' "- [${4:- }] run($2): $3 (agent-ask $1; close this row when done) #high <!-- id:sh-9 -->" >> "$dir/README.md"
}

# close_row <project>: the human ticks every row of the project's sheet.
close_row() { sed -i 's/^- \[ \]/- [x]/' "$HOME/.notes/lab/projects/current/$1/README.md"; }


# sheet_terms: SHEET_OPTS, SHEET_CTX and SHEET_Q as fleet-dispatch's sheet.rs posts a decision sheet, read from that source so
# a test posts the words dispatch does, and sheet_line_opts <kind> <project>, a line's own options (sheet.rs line_opts).
sheet_terms() {
  local rs="$REPO_ROOT/.local/src/fleet/src/dispatch/sheet.rs"
  rs_const() { sed -n "s/^.*const $1: &str = \"\(.*\)\";\$/\1/p" "$rs" | sed 's/\\"/"/g'; }
  SHEET_OPTS=$(rs_const SHEET_OPTS); SHEET_CTX=$(rs_const SHEET_CTX)
  SHEET_Q=$(sed -n 's/^pub(crate) const SHEET_Q: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/.local/src/fleet/src/ask/due.rs")
  [ -n "$SHEET_OPTS" ] && [ -n "$SHEET_CTX" ] && [ -n "$SHEET_Q" ] || fail "sheet.rs or due.rs no longer holds the sheet terms"
  SHEET_LINE_FMT=$(sed -n 's/^    format!("\({p} start=.*\)")$/\1/p' "$rs")
  [ -n "$SHEET_LINE_FMT" ] || fail "sheet.rs line_opts no longer holds the project line's options"
}
sheet_line_opts() { [ "$1" = project ] || return 0; printf '%s' "${SHEET_LINE_FMT//\{p\}/$2}"; }
