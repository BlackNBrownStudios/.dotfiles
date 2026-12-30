# shellcheck shell=bash
# shellcheck disable=SC2034 # TRIAGE, PROJ and SHEET are read by the suites that load this file
# notes inbox-triage: outbox and inbox lines become typed rows, through `notes outbox move`
# and `notes ptask file` only.
#
# The real notes against a sandbox vault: the triager's whole job is the CLI's refusals and
# writes, which a stub would only echo back. The CI rust job builds notes and sets NOTES_BIN;
# without it every case skips, so a stale binary in target/ never fails the Stop tier.
# One file of the setup and fixtures every tests/integ/inbox_triage/*.bats file loads; the old tests/integ/inbox_triage.bats is split by concern so CI shards can spread it.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  load '../../helpers/lab_sheet'
  sandbox_init basic
  agent_conf_seed
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"   # the tools this drives ask `agent-hold` by name (stage and runners holds), on the sandbox HOME; notes reads none
  ln -sf "$REPO_ROOT/.local/bin/agentctl-inbox-plan" "$SANDBOX/bin/agentctl-inbox-plan"   # the sweep kicks the planner by name once a line waits for it
  TRIAGE=triage
  PROJ="$HOME/.notes/lab/projects/current"
  SHEET="$PROJ/scratch/README.md"
  mkdir -p "$PROJ/scratch" "$PROJ/other" "$HOME/.config/notes"
  : >"$PROJ/scratch/summary.md"
  : >"$PROJ/other/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# other' '' 'Version: v0.1.0' '' '## Inbox' '' '## Tasks' '' >"$PROJ/other/README.md"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  echo '{"trackers": {"scratch": {"code": "sc"}, "other": {"code": "ot"}}}' >"$PROJECT_MAP_FILE"
  export INBOX_TRIAGE_CMD=model-stub
  # Call k keeps its prompt in prompt.<k>.txt as well as prompt.txt, and replies model.out.<k>
  # when a test gave one (answer_call), else model.out.
  cat >"$SANDBOX/bin/model-stub" <<'STUB'
#!/usr/bin/env bash
echo called >> "$NOTES_FIXTURE/model.log"
k=$(wc -l < "$NOTES_FIXTURE/model.log")
tee "$NOTES_FIXTURE/prompt.$k.txt" > "$NOTES_FIXTURE/prompt.txt"
if [ -e "$NOTES_FIXTURE/model.out.$k" ]; then cat "$NOTES_FIXTURE/model.out.$k"; else cat "$NOTES_FIXTURE/model.out" 2>/dev/null; fi
STUB
  chmod +x "$SANDBOX/bin/model-stub"
  # The planner's start, recorded: no unit ever starts from a test.
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/systemctl.log"\n' >"$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/systemctl"
  # The inbox page's triage score: judge-eval's cell, canned in judge.json; none written, no score.
  printf '#!/usr/bin/env bash\n[ "$*" = "inbox-triage --json" ] && cat "$NOTES_FIXTURE/judge.json" 2>/dev/null\n' >"$SANDBOX/bin/judge-eval"
  chmod +x "$SANDBOX/bin/judge-eval"
  systems ''
}

# triage <args>: the triager under test, its prompt templates read from this checkout.
triage() { notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage" "$@"; }

# systems <id:aliases>...: the system list `project-stage-check scratch --list` prints (TSV, or
# --json), the vocabulary the triager and `notes ptask` read; none given, it knows no project,
# so a project-stage-check on the host never decides a test's rows.
systems() {
  local s id al tsv="" json=""
  for s in "$@"; do
    [ -n "$s" ] || continue
    id="${s%%:*}" al="${s#*:}"; [ "$al" = "$s" ] && al=""
    tsv+="$id"$'\t'doc$'\t'"$al"$'\t'"the $id"$'\n'
    json+="${json:+,}{\"id\":\"$id\",\"source\":\"doc\",\"aliases\":$(jq -cn --arg a "$al" '$a | split(",") | map(select(. != ""))'),\"is\":\"the $id\"}"
  done
  printf '%s' "$tsv" >"$NOTES_FIXTURE/systems.tsv"
  printf '[%s]' "$json" >"$NOTES_FIXTURE/systems.json"
  cat >"$SANDBOX/bin/project-stage-check" <<'STUB'
#!/usr/bin/env bash
[ "$1" = scratch ] && [ "$2" = --list ] && [ -s "$NOTES_FIXTURE/systems.tsv" ] || { echo "unknown project $1" >&2; exit 2; }
if [ "${3:-}" = --json ]; then cat "$NOTES_FIXTURE/systems.json"; else cat "$NOTES_FIXTURE/systems.tsv"; fi
STUB
  chmod +x "$SANDBOX/bin/project-stage-check"
}

# sheet <inbox lines> <task lines>: scratch's sheet, the agent's rows (agent_board) after its tasks.
sheet() { lab_sheet "$1" "$2" "${AGENT_BOARD:-}"; }

# answer <json line>...: what the model replies, each file answer briefed.
answer() { { echo INBOX-TRIAGE-START; printf '%s\n' "$@" | briefed; echo INBOX-TRIAGE-END; } >"$NOTES_FIXTURE/model.out"; }
# briefed: the route model briefs each line it files (route.md "goal and check"), so a file answer
# that names no goal gets one; a test of a line the model cannot brief gives `"goal": ""`.
briefed() {
  jq -rR '. as $l | (try fromjson catch null) as $o
    | if ($o | type) == "object" and $o.action == "file" and ($o | has("goal") | not)
      then $o + {goal: "the line is done as it asks", check: "a test shows it"} | tojson else $l end'
}

outbox() { printf '# Outbox\n\n## Outbox\n%b' "$1" >"$HOME/.notes/outbox.md"; }

inbox() { sed -n '/^## Inbox/,/^## Tasks/p' "$SHEET"; }

# tasks: the sheet from ## Tasks on, up to a ## Dropped (dropped: the lines `ptask inbox drop` moved there).
tasks() { awk '/^## Dropped$/ {exit} /^## Tasks/ {f=1} f' "$SHEET"; }

dropped() { sed -n '/^## Dropped$/,$p' "$SHEET"; }

# agent_board <task lines>: the agent's rows on scratch's sheet, each `#owner/agent` ahead of its marker; a later
# `sheet` keeps them.
agent_board() {
  AGENT_BOARD=$(printf '%b' "$1" | sed -E '/^- \[.\] /{ /#owner\//!{ / <!--/s/ <!--/ #owner\/agent <!--/; / <!--/!s/$/ #owner\/agent/; }; }')
  if [ -f "$SHEET" ]; then printf '%s\n' "$AGENT_BOARD" >>"$SHEET"; else sheet '' ''; fi
}

# agent_rows: the rows of scratch's sheet the agent owns (#owner/agent), each with its detail lines, written to
# a file whose path it prints.
agent_rows() {
  awk '/^- \[.\] / { f = index($0, "#owner/agent") > 0 } /^[^ \t]/ && !/^- \[.\] / { f = 0 } f' "$SHEET" >"$NOTES_FIXTURE/agent.md"
  echo "$NOTES_FIXTURE/agent.md"
}

# ask_setup: the real agent-ask against the sandbox's ask store, its judge and resume off, so a
# test reads the posted ask and answers it by hand.
ask_setup() {
  ln -sf "$AGENT_ASK" "$SANDBOX/bin/agent-ask"
  sandbox_runner_off ask-judge; sandbox_runner_off ask-resume
}

# the_ask: the one posted ask's file.
the_ask() { find "$HOME/.agent/asks" -name '*.md' -type f; }

events() { jq -r 'select(.action == "dup" or .action == "filed" or .action == "dropped" or .action == "refused" or .action == "left") | .action + " | " + (.id // "-") + " | " + (.why // "") + " | " + .text' "$HOME/.local/state/notes/ingest.jsonl"; }
