# shellcheck shell=bash
# The setup and fixtures the fleet_dispatch_*.bats files that `load 'main'` share; the others load common.bash alone. Split so CI shards can spread them.

load 'common'
bats_require_minimum_version 1.5.0

# --- candidates --------------------------------------------------------------------------

# --- row gates (queue-held-to-board, ar-3121): a row waits on the board, not in the queue ----------

# gate_rbw -- rbw lists what rbw.list holds (nothing until a test writes it); each call is logged.
gate_rbw() {
  stub rbw-fake 'echo "rbw $*" >> "$NOTES_FIXTURE/rbw.calls"; case "$1" in unlocked) ;; list) cat "$NOTES_FIXTURE/rbw.list" 2>/dev/null || true ;; *) exit 9 ;; esac'
  export AGENT_QUEUE_RBW=rbw-fake
}
# gate_ask <id> <status> [answered_by] -- an ask with no options, as agent-ask files it.
gate_ask() {
  mkdir -p "$HOME/.agent/asks/game"
  printf 'id: %s\nstatus: %s\nanswer: go\nanswered_by: %s\nquestion: q?\n' "$1" "$2" "${3:-}" > "$HOME/.agent/asks/game/$1.md"
}
# item_tags <slug> -> the queue item's tags: line
item_tags() { sed -n 's/^tags: //p' "$AGENT_QUEUE_DIR"/*/*-"$1".md; }

# skipv <key> <rule> [reason] [clear] -- a skip verdict on a game agent row, under the current policy; a human
# rule's judge said a person is needed (agent_only false) and named them (capability physical), any other rule's
# that none is, unless SKIPV_AO and SKIPV_CAP say
skipv() {
  local ao=true cap=''
  [[ " design needs-person money prod-write compliance personal " != *" $2 "* ]] || { ao=false cap=physical; }
  verdict game agent "$1" skip
  # bounded: a test fixture value
  jq -c --arg k "$1" --arg r "$2" --arg why "${3:-r}" --argjson c "${4:-true}" --argjson ao "${SKIPV_AO:-$ao}" --arg cap "${SKIPV_CAP-$cap}" \
    'if .key == $k then .rule = $r | .reason = $why | .clear = $c | .agent_only = $ao | .capability = $cap else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

# private_or_skip <what> -> $PRIVATE, the private checkout (read-only: the account home suite_home
# kept), or the test skips naming <what> it left unchecked.
private_or_skip() {
  load '../../helpers/private'
  PRIVATE="${DOTFILES_PRIVATE:-${ACCOUNT_HOME:-}/.dotfiles-private}"
  has_private || skip "no private checkout at $PRIVATE: $1 unchecked"
}

# --- picks -------------------------------------------------------------------------------

# --- judge -------------------------------------------------------------------------------

# epic_fixture [leaf...] -- epic gm-20 on the human sheet and the named leaves under it (#of/gm-20) on
# the agent board, each `<id>:<type>:<size>`, in the shape notes board --json gives them.
epic_fixture() {
  local l id type size
  project game beta "$SANDBOX/repos/game"
  export PLAN_DIRS="$SANDBOX/plans"; mkdir -p "$PLAN_DIRS"
  row game human gm-20 '- [ ] epic(ui): players see their rank #size/l <!-- id:gm-20 -->'
  : > "$NOTES_FIXTURE/board.rows"
  jq -cn '{profile: "bnb", project: "game", owner: "human", id: "gm-20", state: "open", type: "epic", size: "l", parent: null, tags: []}' >> "$NOTES_FIXTURE/board.rows"
  for l in "$@"; do
    IFS=: read -r id type size <<<"$l"
    row game agent "$id" "- [ ] $type(ui): story $id #size/$size #of/gm-20 <!-- id:$id -->"
    jq -cn --arg i "$id" --arg t "$type" --arg s "$size" \
      '{profile: "bnb", project: "game", owner: "agent", id: $i, state: "open", type: $t, size: $s, parent: "gm-20", requested: false, tags: ["of/gm-20"]}' >> "$NOTES_FIXTURE/board.rows"
  done
}
epic_take() { promote "$(jq -cn '{profile: "bnb", project: "game", owner: "human", key: "gm-20"}')" "" "epic(ui): players see their rank" "$@"; }

# conf_keys <file>: the DISPATCH_* keys a conf sets, sorted; code_keys: fleet-dispatch's DISPATCH_CONF_KEYS
conf_keys() { sed -n 's/^\(DISPATCH_[A-Z0-9_]*\)=.*/\1/p' "$1" | sort; }
code_keys() { sed -n '/^DISPATCH_CONF_KEYS=(/,/^)/p' "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch" | grep -oE 'DISPATCH_[A-Z0-9_]+' | grep -vx DISPATCH_CONF_KEYS | sort; }

# age_sightings <minutes> -- every row sprint-stalled has seen unowned was first seen that long ago.
age_sightings() {
  local f="$FLEET_DISPATCH_DIR/sprint-stalled.tsv"
  awk -F'\t' -v OFS='\t' -v d="$(( $1 * 60 ))" '{ $3 -= d; print }' "$f" > "$f.new" && mv "$f.new" "$f"
}

# pool_prom -- a curl that answers prom_q as Prometheus would: the idle comparison keeps the unity pool
# while $NOTES_FIXTURE/busy of its 14 slots is under half, and github_pool_workflow puts repo `game`'s
# workflows on it. Each query goes to $NOTES_FIXTURE/curl.log. CC_PROM_URL names the endpoint: the
# reader queries nothing without one.
pool_prom() {
  export CC_PROM_URL=http://prom.test
  stub curl 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/curl.log"
case "$*" in
  *github_pool_workflow*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"pool\":\"unity\",\"repo\":\"game\"},\"value\":[0,\"3\"]}]}}" ;;
  *) if [ "$(cat "$NOTES_FIXTURE/busy")" -lt 7 ]; then r="{\"metric\":{\"pool\":\"unity\"},\"value\":[0,\"0.2\"]}"; else r=""; fi
     echo "{\"status\":\"success\",\"data\":{\"result\":[$r]}}" ;;
esac'
}

# store_fails <op> <command>... -- the command with that one store op failing, every other op real. Call it under
# `run`, whose subshell ends the fake.
store_fails() {
  FAIL_OP=$1; shift
  eval "real_$(declare -f dispatch_store)"
  dispatch_store() { [ "$1" != "$FAIL_OP" ] || return 1; real_dispatch_store "$@"; }
  "$@"
}

# picks_order -> the row ids a dry fill would queue, in order.
picks_order() { DRY=1 JUDGE_RC='' fill_day | grep -oE ': (ap|gm)-[0-9]+ \[' | tr -d ':[ ' | paste -sd' '; }

# --- pass order: a class under its min_live (ar-4890) ------------------------------------------

# ar-4890, 2026-11-23 13:25: unity at 1 of its min_live 6 while the pass spent its start cap on four
# reds and a cleanup row first, agent-queue listing every red at the top. game is a class with a
# minimum; app's reds and cleanup row are in other classes.
short_game_classes() {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  # bounded: a test fixture value
  jq -n --argjson m "$1" '{on: true, window_days: 7, classes: [
    {name: "bug", share: 15, tags: ["red"]},
    {name: "cleanup", share: 10, tags: ["cleanup"]},
    {name: "unity", share: 20, projects: ["game"], min_live: $m},
    {name: "rest", share: 10, default: true}]}' > "$AGENT_QUEUE_CLASSES"
}
