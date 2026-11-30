# shellcheck shell=bash
# priority.sh - the --priority pass: priority_pass, priority_batch and the answer parser they share.
# Sourced by agentctl-inbox-triage, whose board reads, ask, answered, budget seams and flags it uses;
# split out because agentctl-inbox-triage is at its file cap (shape-grow).

# One --priority answer line -> n, priority, why (the reason slug), split by US.
# shellcheck disable=SC2016 # jq source, not shell
PRIORITY_JQ='fromjson? | select(type == "object" and (.n | type) == "number")
  | [(.n | floor | tostring), ((.priority // "") | tostring), ((.why // "") | tostring)] | join("\u001f")'

# reason_priority <slug>: the priority the reason gives, or nothing for a slug the list does not have.
reason_priority() { awk -F'\t' -v s="$1" '$1 == s && $1 !~ /^#/ { print $2; exit }' "$REASONS_TSV"; }

# priority_batch <project> <lane> <batch json>: one call gives each row a priority and its reason,
# and one `ptask tag --why` writes both (a new priority and reason replace the old). An answer whose
# priority is not its reason's, or whose reason is not on the list, writes nothing. A started row
# is only ever raised (ar-4436), and --reasons keeps a priority a row has unless --retag names it, and says the human lane's lowering without writing it.
priority_batch() {
  local p="$1" lane="$2" batch="$3" listing n prio why want
  local -a ids cur curwhy st
  mapfile -t ids < <(jq -r '.[] | .id' <<<"$batch")
  mapfile -t cur < <(jq -r '.[] | if .untriaged then "" else .priority end' <<<"$batch")
  mapfile -t curwhy < <(jq -r '.[] | .prio_why // ""' <<<"$batch")
  mapfile -t st < <(jq -r '.[] | .state' <<<"$batch")
  # A row whose priority --reasons keeps says so ahead of its text, which carries no tags:
  # the model gives it a reason of that priority, the one answer this pass can write for it.
  listing="$(jq -r --argjson reasons "$REASONS" --arg retag "$RETAG" 'to_entries[]
    | (if .value.untriaged then "" else .value.priority // "" end) as $cur
    | "\(.key + 1). [\(.value.id)] " + (if $reasons == 1 and $cur != "" and $cur != $retag then "(keeps #\($cur)) " else "" end)
      + .value.text' <<<"$batch" | cut -c1-300)"
  ask "$PRIORITY_PROMPT" "${#ids[@]}" "$p ($lane) priority" "$INBOX_PRIORITY_CMD" sized || return
  answered "$p ($lane) priority" || return 1
  local -a seen=()
  while IFS=$'\x1f' read -r n prio why; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#ids[@]}" ] || continue
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    want="$(reason_priority "$why")"
    [ -n "$want" ] && [ "$prio" = "$want" ] || continue
    [ "$prio" = "${cur[n - 1]}" ] && [ "$why" = "${curwhy[n - 1]}" ] && continue
    # --reasons adds a reason and keeps the priority a row has, whoever set it, unless --retag names
    # that priority; even then the human lane's lowering is said, never written.
    if [ "$REASONS" = 1 ] && [ -n "${cur[n - 1]}" ] && [ "$prio" != "${cur[n - 1]}" ]; then
      if [ "${cur[n - 1]}" != "$RETAG" ]; then
        say "$p ($lane): ${ids[n - 1]} would go #${cur[n - 1]} -> #$prio (#why/$why): --reasons keeps a row's own priority"; continue
      elif [ "$lane" = human ] && [ "$(prio_rank "$prio")" -lt "$(prio_rank "${cur[n - 1]}")" ]; then
        say "$p (human): ${ids[n - 1]} would go #${cur[n - 1]} -> #$prio (#why/$why): lowering a person's row needs the person"; continue
      fi
    fi
    # An untagged started row ranks as normal, so a low answer would lower it too.
    [ "${st[n - 1]}" = open ] || [ "$(prio_rank "$prio")" -ge "$(prio_rank "${cur[n - 1]:-normal}")" ] || continue
    # The ingest record names the writer inbox-priority, whoever ran the pass: judge-eval scores
    # these tags as that lane's verdicts (SCORE=priority-kept), so a session or queue item must not
    # take the credit, and the triager's own score must not count them.
    AGENTCTL_NAME=inbox-priority AGENT_QUEUE_ITEM='' CLAUDE_CODE_SESSION_ID='' \
      pt "$p" "$lane" tag --why "$why" "${ids[n - 1]}" && TAGGED=$((TAGGED + 1))
  done < <(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$OUT" | sed '1d;$d' | jq -rR "$PRIORITY_JQ")
  for ((n = 1; n <= ${#ids[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  return 0
}

# The --priority pass: every managed board's open rows with no priority tag (and with
# --retag <word> its open rows tagged #<word>), in batches, the boards with the most such rows first.
# A started row is never asked unless --reasons is on: agent-queue ranks its live item by the row's priority, and a
# re-judge that turned a high plan phase #low queued the next phase behind every other item (ar-4436), so
# priority_batch only ever raises it. --reasons adds every open or started row with no #why/, and keeps its priority.
# An epic is never asked either: it ranks as its most urgent open row, and `ptask tag` refuses it a tag.
priority_pass() {
  local board rows p lane total off size r rc=0
  read_board || return 1
  board="$(managed_board <<<"$BOARD")"
  # shellcheck disable=SC2016 # jq source, not shell
  rows="$(jq -c --arg retag "$RETAG" --arg only "$ONLY" --argjson reasons "$REASONS" '[.rows[]
    | select((.lane == "human" or .lane == "agent") and .id != null and .type != "epic" and ($only == "" or .project == $only)
             and ((.state == "open" and (.untriaged or ($retag != "" and .priority == $retag)))
                  or ($reasons == 1 and (.state == "open" or .state == "doing") and ((.prio_why // "") == ""))))]' <<<"$board")"
  while IFS=$'\t' read -r p lane; do
    [ -n "$p" ] || continue
    local mine; mine="$(jq -c --arg p "$p" --arg l "$lane" '[.[] | select(.project == $p and .lane == $l)] | sort_by(.line)' <<<"$rows")"
    total="$(jq length <<<"$mine")"; off=0
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    while [ "$off" -lt "$total" ]; do
      size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
      priority_batch "$p" "$lane" "$(jq -c --argjson o "$off" --argjson m "$size" '.[$o:$o + $m]' <<<"$mine")"; r=$?
      [ "$r" = "$CALLS_RC_CAPPED" ] && [ "$size" -gt 1 ] && continue
      [ "$r" = "$EX_BUDGET" ] && break 2
      [ "$r" = 0 ] || rc=1
      off=$((off + size))
    done
  done < <(jq -r 'group_by([.project, .lane]) | sort_by(-length) | .[] | [.[0].project, .[0].lane] | @tsv' <<<"$rows")
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
