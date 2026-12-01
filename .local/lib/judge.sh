# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# judge.sh - what every judge lane shares: the rule ids its policy defines, the id that links a
# verdict to its call line, and its verdicts read back in one shape for Langfuse.
#
# A policy defines its rules as bullets that open with the id in parentheses, `- (gate) ...`;
# the policy file (the agent conf's PROMPT) is the one list, so a rule added there is valid
# here with no code change. A dispatch verdict names one, and naming none of them is an `error`;
# an ask verdict's rule is derived from its score (judge_derive). A verdict stays in its subject's store (an ask file's judge_* fields, fleet-dispatch's
# verdicts.jsonl) and carries judge_call, the id of its line in calls.jsonl; the caller passes it
# to agentctl-run as AGENTCTL_CALL_ID.

# shellcheck source=../src/agent-run/lib/calls.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../src/agent-run/lib/calls.sh"
# shellcheck source=settings.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/settings.sh"   # settings_require, for the runner.ask-judge.* settings its callers read

# JQ_EPOCH: a jq def, an ISO time with its offset to epoch seconds; null on anything else. jq's own
# date parsers ignore the offset.
# shellcheck disable=SC2034 # read by agent-ask and judge-eval
JQ_EPOCH='def epoch: if . == null or . == "" then null else
    (.[0:19] + "Z" | fromdateiso8601? // null) as $u | if $u == null then null else
    $u - ((.[19:] | capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")
           | (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60)) // 0) end end;'

# The policy's criteria by what they do to an ask: a human one that holds sends it to the human,
# and so does a needed one that fails. Named here so judge_derive and the hard stops read one list.
JUDGE_HUMAN_CRITERIA='knowledge external taste unclear-ask against-precedent'
JUDGE_NEEDED_CRITERIA='reversible'
# JUDGE_HARD_STOPS: what a DELAY_RULES row can never name, so no wait ever answers it: every rule
# the policy defines (tests/integ/agent_ask/agent_ask_judge.bats holds this list to it), `other`, which no type
# covers, and the types that are the human's by nature. A constant, because a failed read of the
# policy must not open the door.
# shellcheck disable=SC2034 # read by agent-ask
JUDGE_HARD_STOPS="$JUDGE_HUMAN_CRITERIA $JUDGE_NEEDED_CRITERIA gate grounded other product_taste human_fact human_physical_action credential_or_account"

# judge_rules <policy>: its rule ids, one per line.
judge_rules() { sed -n 's/^- (\([a-z][a-z0-9-]*\)) .*/\1/p' "$1" 2>/dev/null; }

# The impact levels, narrowest first: the judge picks one per decision. A human-stop rule is not
# a level: judge_derive flags it apart as `human_only` (docs/priority.md, "Ask impact").
JUDGE_LEVELS='self repo fleet'

# judge_floor <policy> <heading>: the names its `### <heading>` lists as `- \`name\``, one per line.
# No policy lists none: awk given an empty file name reads stdin, which hangs a post on an open pipe.
judge_floor() {
  [ -n "$1" ] || return 0
  awk -v h="### $2" '$0 == h { on = 1; next } /^#/ { on = 0 }
    on && /^- `[^`]+`$/ { s = $0; sub(/^- `/, "", s); sub(/`$/, "", s); print s }' "$1" 2>/dev/null
}

# judge_floor_hit <policy> <text> <heading>...: the first name those headings list that <text>
# contains, any case; fails when none does.
judge_floor_hit() {
  local policy="$1" text="${2,,}" h t; shift 2
  for h in "$@"; do
    while IFS= read -r t; do
      [[ -n "$t" && "$text" == *"${t,,}"* ]] && { printf '%s\n' "$t"; return 0; }
    done < <(judge_floor "$policy" "$h")
  done
  return 1
}

# judge_conf <key> <default>: AGENT_ASK_<key> when set, else ask-judge.conf's <key>, else the
# default. The conf is sourced in a subshell, so nothing else it sets reaches this one.
judge_conf() {
  local env="AGENT_ASK_$1"
  if [ -n "${!env+x}" ]; then printf '%s' "${!env}"; return 0; fi
  ( . "${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}/ask-judge.conf" 2>/dev/null; printf '%s' "${!1:-$2}" )
}

# judge_work_level <policy> <asks root> <item json>: a queue item's work, its PR's changed paths on
# stdin, rated on the ask levels, out one line "<level><TAB><evidence>". critical is what no judge
# ever decides: a path a "Judge authority" name matches (an ask naming one goes to the human as an
# approval), or an item carrying out an ask (`from: ask:<id>`, a tag `ask:<id>`) that the judge
# flagged judge_human_only (external met or reversible not). fleet is a "Fleet floor" match, else
# repo. rc 2 when the policy cannot be read: a failed read must not open the door (JUDGE_HARD_STOPS).
# agent-land holds a critical landing for a second agent's verdict (validate_gate).
judge_work_level() {
  local policy="$1" asks="$2" it="$3" paths hit id f
  [ -r "$policy" ] && [ -n "$(judge_floor "$policy" "Judge authority")" ] || return 2
  paths=$(cat)
  if hit=$(judge_floor_hit "$policy" "$paths" "Judge authority"); then
    printf 'critical\tthe diff touches %s, a Judge authority name in %s\n' "$(grep -iF -m1 -- "$hit" <<<"$paths")" "$policy"
    return 0
  fi
  for id in $(jq -r '[(.from // "" | select(startswith("ask:")) | .[4:]),
      ((.tags // "") | split(" ")[] | select(startswith("ask:")) | .[4:] | sub("=.*"; ""))] | unique[]' <<<"$it" 2>/dev/null); do
    for f in "$asks"/*/"$id".md; do
      [ -f "$f" ] && grep -qx 'judge_human_only: true' "$f" || continue
      printf 'critical\tit carries out ask %s, which the judge flagged human-only: %s\n' "$id" \
        "$(sed -n '/^judge_human_only_evidence: /{s///p;q;}' "$f")"
      return 0
    done
  done
  if hit=$(judge_floor_hit "$policy" "$paths" "Fleet floor"); then
    printf 'fleet\tthe diff touches %s, a Fleet floor name\n' "$(grep -iF -m1 -- "$hit" <<<"$paths")"
  else
    printf 'repo\tno floor name in the diff\n'
  fi
}

# judge_derive: an ask-judge reply on stdin (verdict.schema.json), out one line of JSON: `rule`,
# what decides it (the human criterion met, or the needed one missing; else the ask's type, so a
# type is what goes live), `answerable`, `type`, the criteria that held, `met`, `evidence`, the
# quote behind `rule` (for an answerable verdict, what grounded it), and `reason`, `answer` and
# `settled_by` (empty when the reply leaves it out).
# `grounded` is noted, never a stop: the human took 43 of 45 asks it deferred in the live types.
# Nothing on any other reply, so a criterion left out can never read as answerable. A bundle
# counts its worst item: a human criterion on any decision, a needed one missing on any decision,
# and the widest impact. `level` is that widest impact, `level_evidence` the quote behind it;
# `human_only` is true when external holds or reversible fails on any decision (both hard stops
# already), and `human_only_evidence` is the quote behind it.
judge_derive() {
  jq -cn --arg human "$JUDGE_HUMAN_CRITERIA" --arg needed "$JUDGE_NEEDED_CRITERIA" --arg levels "$JUDGE_LEVELS" '
    first(inputs | ($human | split(" ")) as $human
    | ($needed | split(" ")) as $needed
    | ($human + $needed + ["grounded"]) as $all
    | ($levels | split(" ")) as $levels
    | select(type == "object" and (.type | type) == "string" and .type != ""
        and (.decisions | type) == "array" and (.decisions | length) > 0
        and all(.decisions[]; . as $d | all($all[]; ($d[.].met | type) == "boolean")
              and ((.impact.level | type) == "string") and ($levels | index($d.impact.level)) != null))
    | .decisions as $d
    | def holds($c): if ($human | index($c)) then any($d[]; .[$c].met) else all($d[]; .[$c].met) end;
      first(($human[] | select(holds(.))), ($needed[] | select(holds(.) | not)), null) as $by
    | ($d | max_by(.impact.level as $l | $levels | index($l))) as $top
    | (holds("external") or (holds("reversible") | not)) as $human_only
    | {rule: ($by // .type), answerable: ($by == null), type, met: ([$all[] | select(holds(.))] | join(" ")),
       evidence: ([$d[] | select($by == null or (.[$by].met == (($human | index($by)) != null)))
                   | .[$by // "grounded"].evidence | select(. != "")] | first // ""),
       level: $top.impact.level, level_evidence: ($top.impact.evidence // ""),
       human_only: $human_only,
       human_only_evidence: (if $human_only then
           ([$d[] | (select(.external.met) | .external.evidence), (select(.reversible.met | not) | .reversible.evidence)
             | select(. != "")] | first // "")
         else "" end),
       reason: (.reason // ""), answer: (.answer // ""), settled_by: (.settled_by // "")})' 2>/dev/null
}

# judge_call_id: a fresh call id, in the form agentctl-run gives its own.
judge_call_id() { calls_new_id; }

# judge_ask_docs <asks root>: every ask file under <root>/<project>/ as one JSON object of its
# `key: value` fields, the first line of a key winning (agent-ask's `field`). One jq for all.
judge_ask_docs() {
  local files=()
  [ -d "$1" ] && mapfile -t files < <(find "$1" -mindepth 2 -maxdepth 2 -name '*.md' 2>/dev/null)
  [ "${#files[@]}" -gt 0 ] || return 0
  jq -cRn '[inputs | {f: input_filename} + (capture("^(?<k>[a-z_]+): (?<v>.*)$") // {})]
    | group_by(.f)[] | map(select(.k) | {(.k): .v}) | reverse | add' "${files[@]}" 2>/dev/null
  return 0
}

# judge_verdicts <asks root> <verdicts.jsonl>: every verdict that names its call, one JSON line
# each: {agent, subject, project, value, rule, reason, level, judge_call, at}. The level is
# the ask's judge_level, or the dispatch verdict's tier ("tier 2"), empty when none was
# recorded. An approval the ask judge never sent to the model has no call and is left out; so is
# every verdict written before judge_call existed.
judge_verdicts() {
  local asks="$1" verdicts="$2"
  judge_ask_docs "$asks" | jq -c 'select(.judge_call // "" | length > 0)
    | {agent: "ask-judge", subject: .id, project, value: (.judge | sub(":.*"; "")),
       rule: (.judge_rule // ""), reason: (.judge_reason // ""), level: (.judge_level // ""), judge_call, at: .judged_at}'
  [ -f "$verdicts" ] && jq -c 'select(.judge_call // "" | length > 0)
    | {agent: "dispatch-judge", subject: "\(.project)/\(.lane)/\(.key)", project, value: .verdict,
       rule: (.rule // ""), reason: (.reason // ""), level: (if (.tier // "") == "" then "" else "tier \(.tier)" end), judge_call, at}' "$verdicts" 2>/dev/null
  return 0
}

# judge_langfuse_events <calls.jsonl> <since epoch> <mark epoch>: stdin judge_verdicts lines.
# stdout: one Langfuse score-create event per verdict judged after <mark> and since <since>
# whose call has a session id: a CATEGORICAL score named for the agent, valued with its call,
# its comment the rule and reason, its level in metadata when it has one (a Langfuse score
# takes no tags, so metadata.level is the tag), on the session its call ran as (the trace key).
# The score id is the verdict's, so a resend overwrites it. The timestamp is that epoch in UTC, since an
# ask's judged_at has a basic offset (-0800, fmt.sh now_iso) that Langfuse's datetime check rejects.
# Each event carries `epoch` at the top level for the caller's mark; strip it before sending.
judge_langfuse_events() {
  jq -cn --slurpfile calls <(jq -c 'select(.session_id) | {(.id): .session_id}' "$1" 2>/dev/null) \
    --argjson since "$2" --argjson mark "$3" '
    def epoch: (.[0:19] + "Z" | fromdateiso8601)
      - ((.[19:] | capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")
          | (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60)) // 0);
    ($calls | add // {}) as $sid
    | inputs | . as $v | ($v.at | epoch? // null) as $e
    | select($e != null and $e > $mark and $e >= $since and $sid[$v.judge_call] != null)
    | {id: "jv:\($v.judge_call):\($v.subject):\($e)", type: "score-create", timestamp: ($e | todate), epoch: $e,
       body: {id: "jv:\($v.judge_call):\($v.subject)", sessionId: $sid[$v.judge_call],
              name: $v.agent, value: $v.value, dataType: "CATEGORICAL",
              comment: "\($v.rule): \($v.reason)",
              metadata: ({subject: $v.subject, project: $v.project, rule: $v.rule, judge_call: $v.judge_call}
                + (if ($v.level // "") == "" then {} else {level: $v.level} end))}}'
}
