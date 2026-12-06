# shellcheck shell=bash
# fleet-dispatch lib/verdicts.sh: The judge's model call and its verdict cache, and what a skip does next: exits to the plan inbox or the human sheet and asks on stale skips (report, verdicts, suggest, exits, stale).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# judge <candidates> -- one model call for the unjudged rows; every verdict lands in the cache. Each
# names the policy rule that decided it (`rule`, an id judge_rules reads from the policy) and its
# call (`judge_call`, its calls.jsonl line). Rows the reply left out are asked for once more in a
# call of their own: on 2026-11-11 ucp-469 was left out at 07:18 and judged at 07:33, but its error
# verdict held runner-score red for 24h. A row the calls could not judge gets an `error` verdict
# saying why: the call failed, the reply named no rule of the policy, or both calls left it out.
judge() {
  local cands="$1" verdicts cid rc missing rules caps
  [ -n "$cands" ] || return 0
  # Over the cap, each project's best-ranked row (RANK_JQ) in turn, then each one's second, and so
  # on: in rank order alone the cap re-judged the same agent-runtime rows and never reached notes-cockpit.
  # Within a round a cleanup row goes first, and rank already puts it first in its project; ahead of
  # the rounds it took every slot from a project with no cleanup (review of #1222).
  rules=$(policy_rules) caps=$(capability_names)
  cands=$(jq -sc --argjson max "$DISPATCH_JUDGE_MAX" "$RANK_JQ"'
      rank | to_entries | group_by(.value.project)
      | map(to_entries | map({round: .key, i: .value.key, row: .value.value})) | flatten
      | sort_by(.round, (.row.cleanup // 1), .i) | .[:$max][].row' <<<"$cands")
  [ -r "$DISPATCH_POLICY" ] || { JUDGE_WHY="no policy at $DISPATCH_POLICY"; say "$JUDGE_WHY"; return 1; }
  [ -z "$DISPATCH_SCHEMA" ] || jq -e '.properties.verdicts.type == "array"' "$DISPATCH_SCHEMA" >/dev/null 2>&1 ||
    { JUDGE_WHY="no readable schema with a verdicts array at $DISPATCH_SCHEMA"; say "$JUDGE_WHY"; return 1; }
  mkdir -p "$DIR"
  cid=$(judge_call_id)
  judge_ask "$cands" "$cid" "$rules" "$caps"; rc=$?
  # A budget stop is no verdict on any row, so it leaves no error line and they are judged again.
  if [ "$rc" = "$EX_BUDGET" ]; then touch "$VERDICTS"; say "judge $JUDGE_WHY"; return "$rc"; fi
  # A pass that could not judge must not read as "no row qualifies".
  if [ "$rc" != 0 ] || [ -z "$JUDGE_VERDICTS" ]; then
    verdict_errors "$cands" "$JUDGE_WHY" "$cid" >> "$VERDICTS"
    say "judge $JUDGE_WHY for $(wc -l <<<"$cands") row(s)${JUDGE_REPLY:+: $JUDGE_REPLY}"; return 1
  fi
  verdicts=$JUDGE_VERDICTS
  printf '%s\n' "$verdicts" >> "$VERDICTS"
  size_back "$cands" "$verdicts"
  missing=$(judge_missing "$cands" "$verdicts")
  [ -n "$missing" ] || return 0
  say "judge: the reply left out $(wc -l <<<"$missing") row(s), asking again for them"
  cid=$(judge_call_id)
  judge_ask "$missing" "$cid" "$rules" "$caps"; rc=$?
  # A retry stopped at its budget leaves no error line either; the pass names the stop (settle).
  if [ "$rc" = "$EX_BUDGET" ]; then JUDGE_WHY="the retry for $(wc -l <<<"$missing") left-out row(s) $JUDGE_WHY"; say "judge: $JUDGE_WHY"; return "$rc"; fi
  if [ "$rc" != 0 ]; then
    verdict_errors "$missing" "the reply had no verdict for this row, and the retry $JUDGE_WHY" "$cid" >> "$VERDICTS"
    return 0
  fi
  [ -z "$JUDGE_VERDICTS" ] || { printf '%s\n' "$JUDGE_VERDICTS" >> "$VERDICTS"; size_back "$missing" "$JUDGE_VERDICTS"; }
  verdict_errors "$(judge_missing "$missing" "$JUDGE_VERDICTS")" "neither the reply nor its retry had a verdict for this row" "$cid" >> "$VERDICTS"
}

# judge_acts -> the prompt block that lists each human-only key with its act (capability_acts), so a verdict's
# `capability` is the act a row's step is, never a key whose name sounds near it (ar-7495); nothing without the doc.
judge_acts() {
  local a; a=$(capability_acts "$DISPATCH_CAPABILITIES_DOC")
  [ -z "$a" ] || printf '\n\n## Human-only acts (capabilities.md)\n\n%s' "$(sed 's/^/- /' <<<"$a")"
}

# judge_ask <rows> <call id> <policy rule ids> <capability names> -- one model call for <rows>; on success sets
# JUDGE_VERDICTS to the reply's verdict lines for <rows> (a rule the policy lacks is an `error` line, a
# capability not among the names is recorded empty;
# a verdict on a row not asked is dropped, so a retry cannot re-record one judged already), else
# JUDGE_WHY to why and returns the call's code (EX_BUDGET for a budget stop). JUDGE_REPLY is the
# reply's head, for the log line of a reply with no verdicts.
judge_ask() {
  local rows n prompt wd out rc err schema=()
  JUDGE_VERDICTS='' JUDGE_REPLY=''
  # Rows are numbered and counted: on 2026-11-07 two 40-row passes came back with 39 verdicts,
  # each dropping one row whole (hc-122, ar-269), and a dropped row is asked for again.
  # The count is of the numbered lines themselves, so the two never disagree. Asking was not
  # enough (2026-11-11, ucp-469 dropped from 41), so the call's schema holds the reply to it too.
  rows=$(jq -c '{project, stage, lane, key, text, tier} + (if (.row_size // "") != "" then {size: .row_size} else {} end)
    + (if (.details // "") != "" then {details} else {} end)' <<<"$1" | awk '{ print NR ". " $0 }')
  n=$(grep -c . <<<"$rows")
  prompt="## Rows to judge

$rows$(judge_acts)

## Answer

There are $n rows above. Return exactly $n verdicts in the structured output, one per numbered row, in the same order. Copy project, lane and key exactly as given."
  # The call runs in an empty directory: from inside a repo, that repo's Stop hook runs its
  # tests after the answer, and the model's last message becomes a reply to the hook instead
  # of the verdicts (2026-10-27, run from ~/.dotfiles: every pass failed on one row).
  wd=$(mktemp -d)
  # Claude Code checks the reply against this schema and hands a short one back to the model in
  # the same call, so a dropped row is usually answered there; judge asks once more for the rest.
  if [ -n "$DISPATCH_SCHEMA" ]; then
    judge_schema "$n" "$3" "$4" > "$wd/schema.json" ||
      { rm -rf -- "$wd"; JUDGE_WHY="could not read the schema at $DISPATCH_SCHEMA"; return 1; }
    schema=(--schema "$wd/schema.json")
  fi
  # shellcheck disable=SC2086 # the command is a word list by design (overridable in tests)
  out=$(cd "$wd" && AGENTCTL_CALL_ID="$2" $DISPATCH_JUDGE_CMD ${schema[@]+"${schema[@]}"} -p "$prompt" 2>"$wd/err")
  rc=$?
  err=$(head -c 200 "$wd/err" | tr '\n' ' ')
  rm -rf -- "$wd"
  if [ "$rc" = "$EX_BUDGET" ]; then JUDGE_WHY="stopped at its budget"; return "$rc"; fi
  if [ "$rc" != 0 ]; then JUDGE_WHY="call failed (exit $rc)${err:+: $err}"; return "$rc"; fi
  # The reply is the schema's one object (SCHEMA in the agent's conf); prose yields no verdicts.
  JUDGE_VERDICTS=$(jq -c '.verdicts[]?' <<<"$out" 2>/dev/null |
    jq -c --arg at "$(date -Iseconds)" --arg sig "$(policy_sig)" --arg call "$2" --argjson rules "$3" --argjson caps "$4" \
      --argjson c "$(jq -sc 'map({k: ([.project, .lane, .key] | tostring), line, dsig})' <<<"$1")" '
      select(type == "object"
        and (.project | type) == "string" and (.lane | type) == "string"
        and (.key | type) == "string" and (.verdict == "dispatch" or .verdict == "skip"))
      | ([.project, .lane, .key] | tostring) as $k | select(any($c[]; .k == $k))
      | {project, lane, key, tier, size, area, clear, agent_only, capability: ((.capability // "") as $cap | if any($caps[]; . == $cap) then $cap else "" end), verdict, rule, reason, at: $at,
         policy: $sig, line: ([$c[] | select(.k == $k) | .line] | first),
         dsig: ([$c[] | select(.k == $k) | .dsig] | first), judge_call: $call}
      | . as $v | if any($rules[]; . == $v.rule) then $v
        else {project, lane, key, verdict: "error", reason: "rule \(.rule // "" | tojson) is not in the policy",
              at, policy, line, judge_call} end')
  [ -n "$JUDGE_VERDICTS" ] || { JUDGE_WHY="the reply had no verdicts"; JUDGE_REPLY=${out:0:200}; }
}

# judge_schema <n> <policy rule ids> <capability names> -> the conf's schema held to <n> verdicts, each `rule`
# one of the policy's ids and each `capability` one of the names. The rule enum: "(stage)" (now stage-limit),
# copied with the policy's parentheses, was an error verdict on 2026-11-14 that kept runner-score red for a day.
judge_schema() {
  jq --argjson n "$1" --argjson rules "$2" --argjson caps "$3" '.properties.verdicts += {minItems: $n, maxItems: $n}
    | if ($rules | length) > 0 then .properties.verdicts.items.properties.rule += {enum: $rules} else . end
    | if .properties.verdicts.items.properties.capability then .properties.verdicts.items.properties.capability += {enum: $caps} else . end' "$DISPATCH_SCHEMA"
}

# capability_names -> the JSON array a verdict's `capability` is one of: empty (no person), each key of the
# human-only table of capabilities.md, and each decision class of DISPATCH_HUMAN_CLASSES. A doc that cannot
# be read leaves the classes, so the judge can still name a person.
capability_names() {
  # shellcheck disable=SC2086 # the classes are a word list
  printf '%s\n' "$(capability_keys "$DISPATCH_CAPABILITIES_DOC")" $DISPATCH_HUMAN_CLASSES | jq -Rsc '[""] + (split("\n") | map(select(length > 0)) | unique)'
}

# judge_missing <rows> <verdicts> -> each of <rows> no verdict line names.
judge_missing() {
  jq -c --argjson got "$(jq -sc 'map([.project, .lane, .key] | tostring)' <<<"$2")" \
    'select(([.project, .lane, .key] | tostring) as $k | any($got[]; . == $k) | not)' <<<"$1"
}

# size_back <candidates> <verdicts> -- tag each unsized row (with an id) the judge sized with that
# `#size/`, so the row is the one size store (the human's choice, ask Q0lKDF). The verdict is then
# recorded again for the row's new text, which differs only by that tag, so it is not judged twice.
size_back() {
  local prof p lane key s raw flag
  while IFS=$'\t' read -r prof p lane key s; do
    flag=(); [ "$lane" = agent ] && flag=(--agent)
    np "$prof" ptask "$p" "${flag[@]}" tag --add "size/$s" "$key" >/dev/null 2>&1 || { say "size_back: could not tag $p $key size/$s"; continue; }
    raw=$(row_line "$prof" "$p" "$lane" "$key")
    [ -n "$raw" ] || continue
    jq -c --arg p "$p" --arg l "$lane" --arg k "$key" --arg line "$(row_sig "$raw")" \
      'select(.project == $p and .lane == $l and .key == $k) | . + {line: $line}' <<<"$2" >> "$VERDICTS"
  done < <(jq -r --slurpfile c <(printf '%s\n' "$1") '
    ($c | map({key: ([.project, .lane, .key] | tostring), value: .}) | from_entries) as $by
    | $by[[.project, .lane, .key] | tostring] as $r
    | select($r != null and ($r.row_size // "") == "" and .verdict != "error"
        and ((.size // "") | IN("S", "M", "L")) and (.key | test("^[a-z]{2,4}-[0-9]+$")))
    | [$r.profile, .project, .lane, .key, (.size | ascii_downcase)] | @tsv' <<<"$2")
}

# verdict_errors <rows> <reason> <call id> -- an `error` verdict line for each row. judged_keys
# skips errors, so the next pass judges those rows again.
verdict_errors() {
  [ -n "$1" ] || return 0
  jq -c --arg r "$2" --arg call "$3" --arg at "$(date -Iseconds)" --arg sig "$(policy_sig)" \
    '{project, lane, key, verdict: "error", reason: $r, at: $at, policy: $sig, line, judge_call: $call}' <<<"$1"
}

# exits_eligible -> JSON array of the projects the judge covers (cmd_candidates: a stage from dev on; a draft is left out on purpose, so its plain rows keep their rows and its rollup row, sized m, takes no size exit; not on
# DISPATCH_OFF_PROJECTS), which skip_exits' size exit keeps to.
exits_eligible() {
  local elig='' ep es ec
  for ec in $DISPATCH_PROFILES; do
    while IFS=$'\t' read -r ep es _; do
      [ -n "$ep" ] || continue
      dispatchable "$(stage_of "$es")" && [ -z "$(off_project "$ep")" ] && elig+="$ep"$'\n'
    done < <(notes --profile "$ec" projects 2>/dev/null)
  done
  jq -Rsc 'split("\n") | map(select(length > 0))' <<<"$elig"
}

# exits_size_state -> {rows: {"<project>\t<row>": {failed, exit}}} from the raw verdicts, an empty map
# without them: latest_verdicts drops a failed row's earlier lines and every line a moved exit ended
# (IN_FORCE_JQ), its recorded exit among them.
exits_size_state() {
  [ -f "$VERDICTS" ] && jq -cRn '[inputs | fromjson? | objects | select(.lane == "agent")]
    | {rows: (group_by([.project, .key])
        | map({key: "\(.[0].project)\t\(.[0].key)", value: {failed: ((last | .verdict) == "failed"),
            exit: ((map(select(.verdict != "failed" and .verdict != "cleared")) | last // {}) | .exit)}}) | from_entries)}' "$VERDICTS" 2>/dev/null \
    || echo '{"rows": {}}'
}

# human_merge_set <board json> -> sets HM to {"<project> TAB <id>": <word>}, the DISPATCH_T3_SKIP word, for
# each open agent row no worker takes because of that word (nobody_why, the reason suggest gives), read with
# the regex t3_rows uses: skip_exits' human-merge rows. A row with a gate of any form (load_gates,
# agent-queue's list) not yet clear (gate_wait) waits on it, as sprint-stalled reads it. With no worker table (every row would read as
# one no worker takes) or no gate read, HM is {} and says why.
human_merge_set() {
  local table hm='' p id tags raw body g gs
  HM='{}'
  table=$(workers)
  load_gates
  if [ -z "$table" ]; then say "skip_exits: no workers in $DISPATCH_WORKERS: no human-merge exit this pass"; return 0; fi
  if [ -n "${GATES_FAILED:-}" ]; then say "skip_exits: $GATES_FAILED: no human-merge exit this pass"; return 0; fi
  while IFS=$'\t' read -r p id tags raw; do
    [ -n "$id" ] || continue
    body=${raw#- \[?\] }
    re_icase "${body%%<!--*}" "$DISPATCH_T3_SKIP" || continue
    gs=''; for g in $tags; do [ -z "${GATE_ST[$g]+x}" ] || gs+=" $g"; done
    [ -z "$gs" ] || [ -z "$(gate_wait "$gs" "$id")" ] || continue
    ! row_worker "$table" agent "$raw" || continue
    nobody_why_set "$table" agent "$raw"
    [[ $NOBODY == "tier3 skip: "* ]] && hm+="$p"$'\t'"$id"$'\t'"${NOBODY#tier3 skip: }"$'\n'
  done < <(jq -r '.rows[]? | select(.lane == "agent" and .state == "open" and .id != null)
    | "\(.project)\t\(.id)\t\((.tags_cased // .tags // []) | if length > 0 then join(" ") else "-" end)\t\(.raw)"' <<<"$1")
  HM=$(jq -Rsc 'split("\n") | map(select(length > 0) | split("\t") | {key: "\(.[0])\t\(.[1])", value: .[2]}) | from_entries' <<<"$hm")
}

# HUMAN_ROW_JQ: human_skip_row($d; $n) -> skip_exits' record for a human-lane row whose current verdict is $d (none: no record).
# A human-lane skip takes `hold` whatever its rule (skip_exit_pick): the row is already on the person's sheet, which
# every other exit would send it to, and the hold keeps its skip from expiring, so the judge reads the row again only
# when it changes. Its `planned` field is false: an inbox exit is never taken.
HUMAN_ROW_JQ='def human_skip_row($d; $n): if $d == null then empty else
  "\(.profile)\t\(.project)\t\(.id)\t\($d.line // "-")\t\($d.dsig // "-")\t\(details_json($n))\t\($d.rule)\t\(.requested == true)\tfalse\t\($d | tojson)\t\(.raw)" end;
'
# TOO_BIG_JQ: too_big_row($parents; $elig; $ss) -> this agent row takes the too-big exit with no verdict: sized L or XL, not an
# epic or a parent, in a project the judge covers, no failed session, no #after/ or #pr/ gate, and no exit on record but a spent
# Inbox trip (an inbox exit, or a plan exit from before it, and the row now has its goal: the `planned` of ROW_JQ).
TOO_BIG_JQ='def too_big_row($parents; $elig; $ss): ((.size // "") | ascii_downcase | IN("l", "xl")) and (.type // "") != "epic"
  and ($parents[.id] | not) and (.project as $pj | $elig | index($pj)) != null
  and (($ss.rows["\(.project)\t\(.id)"].failed // false) | not)
  and (any((.tags_cased // .tags // [])[]?; startswith("after/") or startswith("pr/")) | not)
  and (($ss.rows["\(.project)\t\(.id)"].exit == null) or (($ss.rows["\(.project)\t\(.id)"].exit | IN("inbox", "plan")) and planned));
'
# skip_exits [--dry-run] -- give each open agent row whose latest verdict is a skip, still current
# for the row's text, the exit its rule names (policy.md "Always skip"), so no skip parks a row: each
# exit hands the row to its owner (QUEUE.md "Board contract"): the planner by the Inbox, the human by
# their sheet or one ask, a gate's clearer, or its queue item.
# A check(epics) row takes none: reconcile_epics queues its verify item, the judge never needs to.
# Nor does a row fleet-triage triage filed by key (BOARD_KEY_ERE: check(watch), check(alert), fix(hold) and
# the rest): triage's route (agent or human:<sheet>) is the one writer of its lane, and a sheet exit
# here was undone by triage on its next pass, an add and a drop on every pass (ar-6265: board-chain).
# A keyed red that needs a person gets a human:<sheet> route in triage-routes, not an exit here.
#  - inbox (DISPATCH_PLAN_RULES): the row is not work yet, so it goes back to its project's `## Inbox`
#    (`notes ptask --agent unfile`: its text and details as an Inbox line `(was <id>)`, the row dropped
#    `moved: inbox (<why>)`), where inbox-triage leaves it for inbox-plan, which files it again planned (a
#    `goal:` line). Only while DISPATCH_ROUTE is on: off, the row keeps its skip and no exit is stamped
#    (--dry-run says `inbox-wait`). A row already planned that the judge, reading that plan, still skips by
#    such a rule takes the ask exit instead: a second plan would not help, and an L row nobody splits is a
#    decision, never a silent hold (ar-7215), and a decision is an ask, not a sheet row (ar-7699).
#  - human (DISPATCH_HUMAN_RULES): a rule names a person only when the judge also set agent_only false
#    and named a capabilities.md key in `capability` (skip_exit_pick); one naming a decision class
#    (DISPATCH_HUMAN_CLASSES) takes the ask exit, and any other such skip, one recorded before the field
#    among them, takes the inbox exit instead. A row a person is needed for moves to the human sheet as it
#    is (`notes ptask lane human`, its id kept, so a gate #after/ on it still reads it), with its capability
#    line and its #worker/ tag off so no worker takes it there.
#    An open item's unlinked story row (its `item: <slug>` names an item with no row, story_exit) takes
#    `link` instead: linked and started where it is, since a drop leaves that item with no row (ar-7563); a link
#    that fails takes its human or ask exit after all, so no row sits on the board with no exit.
#  - ask: a decision dispatch cannot make (above) stays on the agent board, gated #ask/<id>/start on one
#    gate ask (skip_ask): start or drop, which the judge of asks answers by policy before any reaches the
#    human. start clears the gate and picks takes the row as committed work, drop settles it, and any other
#    answer sends the row to its Inbox (settle_answered_gates). The ask's id rides on the exit record as `ask`.
#  - waits: gated #after/<row> on the first open row its verdict's reason, else its text, names (its
#    own id and #of/ links aside) or #pr/<owner>/<repo>/<N> on a PR named so, when the judge read the
#    rest of it as one it would start (S or M, clear, agent-only, one area): a cleared gate starts a
#    row with no verdict. Any other waits skip takes the inbox exit.
#  - kind: a row of a kind kinds.json turns off (epic aside, and not a parent) never reaches the judge,
#    so with no verdict it takes the human exit, as rule `kind`: no worker or judge reads it on the lane.
#  - size: a row sized L or XL (`#size/`) takes the inbox exit as rule `too-big` whatever the judge has
#    said or not yet said (it judges only the rows a pass reaches, and one no worker takes never gets there):
#    a skip that names a human rule or a gate keeps its own exit. Not an epic, a parent, a row gated
#    #after/ or #pr/, one whose session failed, one in a project the judge does not cover, or one whose
#    verdict already carries another exit. A sized row already planned (a `goal:` line) that is still L
#    takes the ask exit: the planner only wrote the same plan again (ar-5230: 15 of 46 inbox-plan misses in
#    a week).
#  - human-merge: a row no worker takes whose text names a DISPATCH_T3_SKIP word (nobody_why's "tier3
#    skip") is never judged, since t3_rows leaves it out, so with no verdict it takes the human exit as rule
#    `human-merge`: the human-merge list never starts unattended, and on the agent lane such a row stalled
#    its sprint for good (ar-4527: ucp-2700 on "dns"). Not an epic, a parent, a failed row, one in a
#    project the judge does not cover, one with an exit on record but a spent Inbox trip, or one with a gate not
#    yet clear (it waits on that). It goes first: before a judge's skip, which no worker could act on and
#    which may predate the word, and before the size exit, so a sized row with such a word reaches the person. With no worker table (every row would read as one no worker takes) or no gate
#    read, that pass gives no such exit.
#  - A human-lane row the judge skips (the `board` worker reads both lanes) takes `hold` whatever the rule: it
#    is already on the person's sheet, so no other exit has anywhere to send it, and the hold keeps its skip
#    from expiring (DISPATCH_SKIP_TTL_HOURS), so the judge reads it again only when it changes. An epic and a
#    parent are never judged, and a row with no id yet (the feed has none to key it by) takes none.
# Each exit taken appends the verdict again with `exit` (and `exit_at`) to verdicts.jsonl, so counting
# exits is a jq query, and that latest verdict, carrying its exit, is not taken again; an exit that moved
# the row off the board ends its record (IN_FORCE_JQ), so a row back on the board is judged afresh. At most
# DISPATCH_EXIT_MAX exits a pass (0 is no cap), so a backlog of skips drains over passes, not in one. A
# row already started is left alone. --dry-run writes nothing and prints `<exit> TAB <project> TAB <id> TAB
# <rule>` per row (`inbox-wait` for an inbox exit while DISPATCH_ROUTE is off), then the counts. Sets
# EXITS_TAKEN and EXITS_HELD.
skip_exits() {
  local dry='' board rows p prof id raw line dsig dj rule req planned d e pick body why gate hm g
  local -a det dargs
  local -A ids=() n=() gated=()
  case "${1:-}" in
    '') ;;
    --dry-run) dry=1 ;;
    *) say "usage: fleet-dispatch exits [--dry-run]"; return 2 ;;
  esac
  EXITS_TAKEN=0 EXITS_HELD=0
  board=$(notes board --json 2>/dev/null) || { say "skip_exits: notes board --json failed"; return 0; }
  human_merge_set "$board"; hm=$HM
  while IFS= read -r id; do [ -z "$id" ] || ids[$id]=1; done < <(jq -r '.rows[]? | select(.id != null) | .id' <<<"$board")
  # gated[<row id>]: an open row waits on it (#after/), so its exit must leave the row where that gate
  # reads it; a drop to the Inbox leaves none, and the gate would read dead (ar-1380).
  while IFS= read -r id; do [ -z "$id" ] || gated[$id]=1; done < <(jq -r '.rows[]? | select(.state == "open" or .state == "doing")
    | (.tags_cased // .tags // [])[] | select(startswith("after/")) | .[6:]' <<<"$board")
  # A row of a kind fill turns off (KIND_ON: kinds.json under its live kinds.*.enabled settings; not epic) never
  # reaches the judge, so it has no verdict: it takes the human exit as rule `kind`, its line `-` (no verdict to
  # hold), unless it is a parent or its latest raw verdict already carries an exit, of any rule (a move that failed,
  # or a row the human moved back: an exit IN_FORCE_JQ ended still counts here, so the row is not sent twice).
  local k off=''; load_kinds; for k in "${!KIND_ON[@]}"; do [ "${KIND_ON[$k]}" != false ] || [ "$k" = epic ] || off+=" $k"; done
  # The size exit reads no verdict, so it keeps to the projects the judge covers, and reads each row's
  # exit and failure from the raw verdicts (exits_size_state).
  local elig ss; elig=$(exits_eligible); ss=$(exits_size_state)
  rows=$(jq -r --argjson prules "$(policy_rules)" --argjson n "$DISPATCH_DETAIL_CHARS" \
      --arg off "$off" --argjson elig "$elig" --argjson hm "$hm" --slurpfile ssf <(printf '%s\n' "$ss") \
      --arg at "$(date -Iseconds)" --arg sig "$(policy_sig)" \
      --slurpfile v <(latest_verdicts) "$ROW_JQ$HUMAN_ROW_JQ$TOO_BIG_JQ"'
    ($v | map(select((.lane == "agent" or .lane == "human") and .verdict == "skip" and .exit == null and usable($prules)))
       | map({key: "\(.project)\t\(.lane)\t\(.key)", value: .}) | from_entries) as $by
    | $ssf[0] as $ss
    | ($off | split(" ") | map(select(. != "") | {key: ., value: true}) | from_entries) as $off
    | (.open_of // error("notes board --json has no open_of (an old notes? notes-bootstrap --build-only)")) as $parents
    | .rows[]? | select(.state == "open" and .id != null and (plan_tagged | not) and "\(.type)(\(.area))" != "check(epics)"
        and (bench_keyed | not) and (.lane == "agent" or (.lane == "human" and (.type // "") != "epic" and ($parents[.id] | not))))
    | $by["\(.project)\t\(.lane)\t\(.id)"] as $d
    | if .lane == "human" then human_skip_row($d; $n) elif $hm["\(.project)\t\(.id)"] != null and (.type // "") != "epic" and ($parents[.id] | not)
          and (.project as $pj | $elig | index($pj)) != null
          and (($ss.rows["\(.project)\t\(.id)"].failed // false) | not)
          and ($ss.rows["\(.project)\t\(.id)"].exit | IN(null, "inbox", "plan")) then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\thuman-merge\t\(.requested == true)\tfalse\t\({project, lane: "agent", key: .id, verdict: "skip", rule: "human-merge", reason: "its text names \($hm["\(.project)\t\(.id)"]), on the human-merge list (DISPATCH_T3_SKIP)", at: $at, policy: $sig} | tojson)\t\(.raw)"
      elif $d != null then
        "\(.profile)\t\(.project)\t\(.id)\t\($d.line)\t\($d.dsig // "-")\t\(details_json($n))\t\($d.rule)\t\(.requested == true)\t\(planned)\t\($d | tojson)\t\(.raw)"
      elif $off[.type // ""] and ($parents[.id] | not) and $ss.rows["\(.project)\t\(.id)"].exit == null then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\tkind\t\(.requested == true)\tfalse\t\({project, lane: "agent", key: .id, verdict: "skip", rule: "kind", reason: "kind \(.type) is off", at: $at, policy: $sig} | tojson)\t\(.raw)"
      elif too_big_row($parents; $elig; $ss) then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\ttoo-big\t\(.requested == true)\t\(planned)\t\({project, lane: "agent", key: .id, verdict: "skip", size: (.size | ascii_upcase), rule: "too-big", reason: "row is size \(.size | ascii_upcase)", at: $at, policy: $sig} | tojson)\t\(.raw)"
      else empty end' <<<"$board")
  # raw last: read hands it the rest of the line; details_json and the verdict are JSON, with no bare
  # tab. No field is empty: a tab is IFS whitespace, so read would fold an empty one into its neighbour
  while IFS=$'\t' read -r prof p id line dsig dj rule req planned d raw; do
    [ -n "$id" ] || continue
    # the verdict must still hold for the row as it reads now (ROW_JQ holds)
    [ "$line" = - ] || [ "$(row_sig "$raw")" = "$line" ] || continue
    [ "$dsig" = - ] || [ "$(detail_sig "$dj")" = "$dsig" ] || continue
    body=${raw#- \[?\] }; body=${body%%<!--*}; body=${body%"${body##*[![:space:]]}"}
    e=$(skip_exit_pick ids "$rule" "$id" "$body" "$d" "$planned" "$dsig" "$line")
    [ -n "$e" ] || continue
    gate=${e#*$'\t'}; e=${e%%$'\t'*}; pick=$e
    case "$e" in
      human | ask) e=$(story_exit "$p" "$id" "$board") || e=$(owner_exit "$pick") ;;
      # a row an open row gates #after/ on stays where that gate reads it: a drop would leave the gate dead (ar-1380)
      inbox) [ -z "${gated[$id]-}" ] || e=ask ;;
    esac
    if [ "$e" = inbox ] && [ "$DISPATCH_ROUTE" != 1 ]; then
      [ -z "$dry" ] || { printf 'inbox-wait\t%s\t%s\t%s\n' "$p" "$id" "$rule"; n[inbox-wait]=$(( ${n[inbox-wait]:-0} + 1 )); }
      continue
    fi
    if [ -n "$dry" ]; then
      printf '%s\t%s\t%s\t%s\n' "${gate:-$e}" "$p" "$id" "$rule"
      n[$e]=$(( ${n[$e]:-0} + 1 ))
      continue
    fi
    [ "$e" = hold ] || [ "$DISPATCH_EXIT_MAX" = 0 ] || [ "$EXITS_TAKEN" -lt "$DISPATCH_EXIT_MAX" ] || break
    [ "$e" != link ] || story_link "$prof" "$p" "$id" "$board" || e=$(owner_exit "$pick")
    case "$e" in
      inbox)
        why=$(exit_why "$rule" "$d")
        np "$prof" ptask "$p" --agent unfile --why "$why" "$id" </dev/null >/dev/null 2>&1 || { say "skip_exits: notes would not unfile $p $id to its Inbox"; continue; } ;;
      gate)
        np "$prof" ptask "$p" --agent tag --add "$gate" "$id" >/dev/null 2>&1 || { say "skip_exits: could not gate $p $id #$gate"; continue; }
        e=$gate ;;
      hold) EXITS_HELD=$(( EXITS_HELD + 1 )) ;;
      ask) d=$(ask_exit "$prof" "$p" "$id" "$body" "$rule" "$d" "$board" "$planned") || continue ;;
      sheet)
        # The row itself moves to the human lane, its id kept (so a row gated #after/ on it still is), its
        # #worker/ tag off so no worker takes it there, and the capability line saying why it is the human's.
        mapfile -t det < <(sheet_detail_lines "$rule" "$d")
        dargs=(); for g in "${det[@]}"; do dargs+=(--detail "$g"); done
        np "$prof" ptask "$p" lane human "${dargs[@]}" "$id" >/dev/null 2>&1 || { say "skip_exits: notes would not move $p $id to the human lane"; continue; }
        for g in $(grep -oE '(^|[[:space:]])#worker/[^[:space:]]+' <<<"$body" | tr -d ' #'); do
          np "$prof" ptask "$p" tag --remove "$g" "$id" >/dev/null 2>&1 || true
        done ;;
    esac
    [ "$e" = hold ] || EXITS_TAKEN=$(( EXITS_TAKEN + 1 ))
    mkdir -p "$DIR"   # a kind exit can be the first verdict on record
    # a sized row's verdict holds for the row as it reads now, as a judge's does
    [ "$rule" != too-big ] || [ "$line" != - ] || d=$(jq -c --arg l "$(row_sig "$raw")" '. + {line: $l}' <<<"$d")
    jq -c --arg e "$e" --arg at "$(date -Iseconds)" '. + {exit: $e, exit_at: $at}' <<<"$d" >> "$VERDICTS"
  done <<<"$rows"
  if [ -n "$dry" ]; then
    for e in "${!n[@]}"; do printf '%s %s\n' "$e" "${n[$e]}"; done | sort | paste -sd' ' | sed 's/^/exits: /'
    return 0
  fi
  [ "$EXITS_TAKEN" = 0 ] || say "gave $EXITS_TAKEN skipped row(s) their exit"
  [ "$EXITS_HELD" = 0 ] || say "held $EXITS_HELD skipped row(s) where they are (a human-lane row on the human sheet): no person is needed for them"
  return 0
}

# owner_exit <pick> -> where a row skip_exit_pick sent `human` or `ask` goes when it is no story row to link:
# the human sheet for a person's act, one ask for a decision.
owner_exit() { if [ "$1" = human ]; then echo sheet; else echo ask; fi; }

# exit_why <rule> <verdict json> -> the why an inbox exit records on the row's drop: "dispatch skipped it", which
# judge-eval's skip_move reads, then the judge's reason on one line of plain ASCII, no # (a tag) or <> (a marker end).
exit_why() { echo "dispatch skipped it ($1): $(jq -r '.reason // ""' <<<"$2" | tr -cd ' -~\n' | tr '\n' ' ' | tr -d '#<>' | sed 's/ *$//')"; }

# story_slug <project> <row id> <board json> -> the queue item the row's last `item: <slug>` line names (file_story
# writes it last), when that item is open and has no row of its own; nothing, and exit 1, otherwise.
story_slug() {
  local s
  s=$(jq -r --arg p "$1" --arg id "$2" 'last(.rows[]? | select(.project == $p and .id == $id) | .details[]?
    | select(startswith("item: ")) | ltrimstr("item: ")) // empty' <<<"$3")
  [ -n "$s" ] && agent-queue show "$s" --json 2>/dev/null </dev/null | jq -e '.state != "done" and ((.row // "") == "")' >/dev/null && echo "$s"
}

# story_exit <project> <row id> <board json> -> `link`, exit 0, for an agent row a human rule skips that is an
# open item's unlinked story row (story_slug), else exit 1. Its human exit would drop the row and leave the item
# with no row, which the nightly briefs check counts as a FAIL (doctor_fail): three plan phases whose rows a hand
# outbox drain filed unlinked went to the sheet that way on 2026-12-02 (ar-7563). skip_exits links it instead.
story_exit() { story_slug "$@" >/dev/null && echo link; }

# story_link <profile> <project> <row id> <board json> -- link the row to its item (agent-queue link starts it, so
# no pass judges it again) and log it; exit 1, said, when the item is no longer row-less or the link fails.
story_link() {
  local s out
  s=$(story_slug "$2" "$3" "$4") || return 1
  if out=$(agent-queue link "$s" "$2:$3" "profile=$1" 2>&1 </dev/null); then
    logline "skip_exits: $2 agent row $3 is the story row of queue item $s, so it is linked to it, not moved off the board"
  else
    say "skip_exits: $2 agent row $3 names queue item $s, which has no row, but would not link (${out##*$'\n'}), so it takes its human exit"; return 1
  fi
}

# sheet_detail_lines <rule> <verdict json> -> the sheet row's detail lines, one a line: for a human rule,
# `capability: <name>`, the person's part the verdict names, so the row says why it is the human's.
sheet_detail_lines() {
  [[ " $DISPATCH_HUMAN_RULES " != *" $1 "* ]] || jq -r '.capability // "" | select(. != "") | "capability: \(.)"' <<<"$2"
}

# skip_exit_pick <ids array name> <rule> <id> <body> <verdict json> <planned> <dsig> <line> -> "<exit> TAB <gate>"
# for the exit a skip takes, or nothing when it takes none this pass. A waits skip gates on what it names
# when that is safe, else takes the inbox exit; a plan rule takes it; a human rule is a person's act only when
# the judge also set agent_only false and named a capabilities.md key in `capability`; one naming a decision
# class (DISPATCH_HUMAN_CLASSES) takes `ask`, a decision the judge of asks answers by policy first; any other
# (none named, or a verdict recorded before the field) takes the inbox exit, so the planner shapes it: on
# 2026-12-03, 214 of the 422 human sheet rows were agent rows a human rule had moved there (plan
# id-like-to-go-fluffy-pelican). A row already planned takes `ask` in place of the inbox: a second plan would
# not help, and a row nobody can start or split is a decision, never a silent hold (ar-7215), and not the
# person's act (ar-7699).
skip_exit_pick() {
  [ "$(jq -r '.lane' <<<"$5")" != human ] || { printf 'hold\t\n'; return; }
  local -n _ids=$1
  local rule=$2 id=$3 body=$4 d=$5 planned=$6 dsig=$7 line=$8 e='' gate='' cap
  if [ "$rule" = waits ]; then
    gate=$(waits_gate "$id" "$(jq -r '.reason // ""' <<<"$d")" "$body")
    if [ -n "$gate" ] && [[ $gate == after/* ]] && [ -z "${_ids[${gate#after/}]:-}" ]; then gate=''; fi
    [ -n "$gate" ] && jq -e '(.size | IN("S", "M")) and .clear == true and .agent_only == true and ((.area // "") != "")' <<<"$d" >/dev/null || gate=''
    if [ -n "$gate" ]; then e=gate; else e=inbox; fi
  elif [[ " $DISPATCH_PLAN_RULES " == *" $rule "* ]]; then e=inbox
  elif [ "$rule" = kind ] || [ "$rule" = human-merge ]; then e=human
  elif [[ " $DISPATCH_HUMAN_RULES " == *" $rule "* ]]; then
    cap=$(jq -r 'if .agent_only == true then "" else .capability // "" end' <<<"$d")
    if [ -z "$cap" ]; then e=inbox
    elif [[ " $DISPATCH_HUMAN_CLASSES " == *" $cap "* ]]; then e=ask
    else e=human; fi
  fi
  [ -n "$e" ] || return 0
  if [ "$e" = inbox ] && [ "$planned" = true ]; then
    # a plan made before the verdict that dsig cannot date: the judge may not have read it yet (a
    # sized row has no verdict to read it: its plan is made and the row is still L)
    [ "$dsig" != - ] || [ "$line" = - ] || return 0
    e=ask
  fi
  printf '%s\t%s\n' "$e" "$gate"
}

# ask_gate_row <profile> <project> <row id> <options> <recommend> <why> <context> <question> -> the id of a gate
# ask posted for the agent row, which is gated #ask/<id>/start on it: start clears the gate, so picks takes the row
# as committed work; drop settles it, and any other answer sends the row to its Inbox (settle_answered_gates).
# Exit 1 when the ask did not post, 2 when the row would not take the gate (the ask is cancelled, its id printed).
ask_gate_row() {
  local aid
  aid=$(env -u CLAUDE_CODE_SESSION_ID -u TMUX -u TMUX_PANE -u AGENTCTL_NAME agent-ask post --kind gate --project "$2" ${1:+--profile "$1"} \
      --options "$4" --recommend "$5" --why "$6" --context "$7" -- "$8" </dev/null 2>/dev/null | tail -n 1)
  [[ $aid =~ ^[A-Za-z0-9_-]+$ ]] || return 1
  echo "$aid"
  np "$1" ptask "$2" --agent tag --add "ask/$aid/start" "$3" </dev/null >/dev/null 2>&1 && return 0
  agent-ask cancel "$aid" "fleet-dispatch could not gate row $3 on it" </dev/null >/dev/null 2>&1
  return 2
}

# skip_ask <profile> <project> <row id> <body> <rule> <verdict json> <board json> <planned> -- the `ask` exit's gate
# ask (ask_gate_row): start the row as it reads now, or drop it. A decision (a DISPATCH_HUMAN_CLASSES capability)
# recommends start, and its class makes the ask the human's (.config/agent-ask/policy.md "The human's"). Any other
# row is one the judge cannot start that the Inbox cannot take: planned already (its ask carries its plan lines),
# or gated on by an open row. That ask says a split or rewrite is the new rows filed and then drop, and recommends
# drop, so the judge of asks never starts it on a recommendation. Prints the ask id; exits as ask_gate_row.
skip_ask() {
  local text reason cap ctx q rec why
  text=$(sed -E 's/[^ -~]|[#"]//g' <<<"$4" | cut -c1-120)
  reason=$(jq -r '.reason // "" | gsub("[^ -~]|[#\"]"; "") | .[0:300]' <<<"$6")
  cap=$(jq -r '.capability // ""' <<<"$6")
  if [ -n "$cap" ] && [[ " $DISPATCH_HUMAN_CLASSES " == *" $cap "* ]]; then
    ctx="$3 is a row on the $2 board: \"$text\". The dispatch judge skipped it ($5) as a $cap decision it cannot make${reason:+: $reason}."
    q="Board row $3 waits on a $cap decision: start it as it reads, or drop it?"
    rec=start why="the rest of the row is agent work; the $cap call is the only step dispatch cannot take"
  else
    if [ "${8:-}" = true ]; then
      ctx=$(jq -r --arg p "$2" --arg id "$3" '[.rows[]? | select(.project == $p and .id == $id) | .details[]?] | join("; ")
        | gsub("[^ -~]|[#\"]"; "") | .[0:400]' <<<"$7")
      ctx="$3 is a row on the $2 board: \"$text\". inbox-plan planned it${ctx:+ ($ctx)} and"
    else
      ctx="$3 is a row on the $2 board: \"$text\". Open rows wait on it (#after/), so it stays on the board, and"
    fi
    if [ "$5" = too-big ]; then
      ctx+=" dispatch still reads it as too big for one session${reason:+: $reason}."
      q="Start board row $3 as one session, though it is size L?"
      why="one session on an L row rarely lands; split parts read clearer to the judge"
    else
      ctx+=" the dispatch judge still skips it ($5)${reason:+: $reason}."
      q="Start board row $3 as it reads, though the dispatch judge skips it ($5)?"
      why="a row the judge cannot start reads clearer rewritten or split, and the judge reads the new rows afresh"
    fi
    ctx+=" To split or rewrite it, file the new rows and answer drop."
    rec=drop
  fi
  ctx+=" Dispatch holds it until this is answered; any other answer sends it to the $2 Inbox to be reshaped."
  ask_gate_row "$1" "$2" "$3" "start=start the row as it reads now, past the judge's skip|drop=drop the row from the board" \
    "$rec" "$why" "$ctx" "$q"
}

# ask_exit <profile> <project> <row id> <body> <rule> <verdict json> <board json> <planned> -> the verdict json with the id
# of the gate ask skip_ask posted for the row, the ask exit's record; says why and exits 1 when the ask did not
# post or the row could not be tagged (that ask cancelled), so a later pass asks again.
ask_exit() {
  local aid rc=0
  aid=$(skip_ask "$@") || rc=$?
  case "$rc" in
    0) logline "skip_exits: asked about $2 agent row $3 ($5): ask $aid"; jq -c --arg a "$aid" '. + {ask: $a}' <<<"$6" ;;
    1) say "skip_exits: the ask for $2 $3 did not post" >&2; return 1 ;;
    *) say "skip_exits: could not gate $2 $3 on ask $aid, so a later pass asks again" >&2; return 1 ;;
  esac
}

# route [--dry-run] -- each open agent row with no live owner (row-state) moved to the owner its state names: route_rows
# over a fresh report. A pass runs route_rows over its own record when DISPATCH_ROUTE=1 (row_state_write).
cmd_route() {
  local dry='' f out rc=0
  case "${1:-}" in '') ;; --dry-run) dry=1 ;; *) say "usage: fleet-dispatch route [--dry-run]"; return 2 ;; esac
  out=$(cmd_row_state --dry-run --json) || rc=$?
  [ "$rc" != 2 ] || { echo "$out"; return 2; }
  f=$(mktemp) || return 2
  printf '%s\n' "$out" > "$f"
  route_rows "$f" ${dry:+--dry-run}; rc=$?
  rm -f "$f"
  return "$rc"
}

# exits_pass -- the run pass's exits: each skip takes the exit its rule names (skip_exits: the Inbox, the human, a gate)
# unless promote is held; then the pass records each row's owner (row_state_write), which starved reads, and route_rows
# moves the unowned ones only when DISPATCH_ROUTE=1 and promote is not held.
exits_pass() {
  stage_held promote >/dev/null || skip_exits; pass_mark exits
  row_state_write || return 0
  [ "$DISPATCH_ROUTE" = 1 ] || return 0
  stage_held promote >/dev/null || route_rows "$ROW_STATE"
}

# route_rows <row-state json file> [--dry-run] -- each row the record reads unowned taken to its owner (QUEUE.md, Board
# contract): a shaping row unfiled to its project's Inbox, where the planner shapes it; a human row with no gate of its
# own (a kind turned off, a park), and a shaping row the planner already planned (a goal: line) or an open row gates
# #after/ on (an unfile would leave that gate dead, ar-1380), put to the human by one start/drop gate ask (ask_gate_row),
# any other answer to which sends it to the Inbox (settle_answered_gates). A #requested shaping row is never unfiled
# unasked: the human asked for it, so its ask offers inbox or drop instead, since a start would leave it unshaped
# (mighty-dawn P5). A row behind an #rbw/ gate no ask names is asked once, the ask naming each entry, which is the
# open ask the gate's owner reads. A row is asked once ($ROUTE_ASKED), so one a
# start answer did not free is left for starved, not asked again. An epic, a row on an open ask, a row behind another
# gate (an #hold/row- that a start would not clear) and a row of any other state stay, for starved to name
# (stuck_rows). At most DISPATCH_EXIT_MAX moves a run (0 is no cap), as skip_exits. --dry-run prints
# `<inbox|ask|shape> TAB <project> TAB <id> TAB <why>` per row (shape: the inbox|drop ask) and moves nothing.
route_rows() {
  local dry='' board rows to prof p id why body text aid q opts rec ctx moved=0
  [ "${2:-}" != --dry-run ] || dry=1
  board=$(notes board --json 2>/dev/null) || { say "route: notes board --json failed"; return 1; }
  rows=$(jq -r --slurpfile b <(printf '%s\n' "$board") --rawfile asked <(cat "$ROUTE_ASKED" 2>/dev/null) '
    ($b[0].rows // [] | map(select(.id != null and .lane == "agent")) | map({key: "\(.project)\t\(.id)", value: .}) | from_entries) as $by
    | ([$b[0].rows[]? | select(.state == "open" or .state == "doing") | (.tags_cased // .tags // [])[] | select(startswith("after/"))
        | {key: .[6:], value: true}] | from_entries) as $gated
    | ($asked | split("\n") | map(select(. != "") | {key: ., value: true}) | from_entries) as $was
    | .rows[]? | select((.live | not) and (.state | IN("shaping", "human"))) | . as $r | $by["\(.project)\t\(.key)"] as $row
    | select($row != null and ($row.type // "") != "epic" and (($row.tags_cased // $row.tags // []) | any(startswith("ask/")) | not))
    | (if $r.state == "shaping" and (any($row.details[]?; test("^goal:"; "i")) | not) and ($gated[$r.key] | not) then (if $row.requested == true then "shape" else "inbox" end)
       elif ($r.state == "human" and ($r.why | startswith("#")) and ($r.why | startswith("#rbw/") | not)) or $was["\($r.project)\t\($r.key)"] then empty
       else "ask" end) as $to
    | [$to, $row.profile // "-", .project, .key, (.why | gsub("[\t\n]"; " ")), $row.raw] | join("\u001f")' "$1") ||
    { say "route: the row-state record $1 did not parse"; return 1; }
  while IFS=$'\x1f' read -r to prof p id why body; do
    [ -n "$id" ] || continue
    [ "$prof" != - ] || prof=''
    [ "$DISPATCH_EXIT_MAX" = 0 ] || [ "$moved" -lt "$DISPATCH_EXIT_MAX" ] || break
    [ -z "$dry" ] || { printf '%s\t%s\t%s\t%s\n' "$to" "$p" "$id" "$why"; continue; }
    # An #rbw/ row's ask names each entry as a whole word, which is what makes its gate's owner live (ROW_STATE_JQ $aw).
    q="Start board row $id as agent work, or drop it?"
    opts="start=start the row as agent work as it reads now|drop=drop the row from the board" rec=drop
    ctx="Dispatch holds it until this is answered; any other answer sends it to the $p Inbox to be reshaped."
    [[ "$why" != '#rbw/'* ]] || { q=$(grep -o '#rbw/[^ ;,]*' <<<"$why" | cut -c6- | paste -sd' ')
      q="Add the rbw entry ${q// /, the rbw entry } and start board row $id as agent work, or drop it?"; }
    [ "$to" != shape ] || { q="Send board row $id to the $p Inbox to be shaped, or drop it?"; rec=inbox
      opts="inbox=send it to the Inbox, where the planner shapes it|drop=drop the row from the board"
      ctx="Dispatch holds it until this is answered; inbox, or any answer but drop, sends it to the $p Inbox to be shaped."; }
    # The why goes into a drop stamp or an ask: one line of plain ASCII, no # (a tag), <> (a marker end) or ".
    why=$(tr -cd ' -~' <<<"$why" | tr -d '#<>"' | cut -c1-300)
    if [ "$to" = inbox ]; then
      np "$prof" ptask "$p" --agent unfile --why "dispatch routes it to the planner: $why" "$id" </dev/null >/dev/null 2>&1 ||
        { say "route: notes would not unfile $p $id to its Inbox"; continue; }
      logline "route: unfiled $p agent row $id to its Inbox ($why)"
    else
      body=${body#- \[?\] }; body=${body%%<!--*}
      text=$(sed -E 's/[^ -~]|[#"]//g' <<<"$body" | cut -c1-120)
      aid=$(ask_gate_row "$prof" "$p" "$id" "$opts" "$rec" \
        "a row dispatch does not start as it reads is not agent work until someone says it is" \
        "$id is a row on the $p board: \"$text\". Dispatch does not start it ($why). $ctx" "$q") || { say "route: the ask for $p $id did not post or gate the row"; continue; }
      mkdir -p "${ROUTE_ASKED%/*}" && printf '%s\t%s\n' "$p" "$id" >> "$ROUTE_ASKED"
      logline "route: asked about $p agent row $id ($why): ask $aid"
    fi
    moved=$(( moved + 1 ))
  done <<<"$rows"
  [ -n "$dry" ] || [ "$moved" = 0 ] || say "routed $moved unowned row(s) to their owner"
  return 0
}

# waits_gate <own id> <text>... -> the gate a waits skip waits behind: `pr/<owner>/<repo>/<N>` for the
# first `<owner>/<repo>#<N>`, else `after/<id>` for the first row id (not <own id>, not an #of/ or
# #after/ link), searching each text in turn; nothing when none names one.
waits_gate() {
  local own="$1" t m
  shift
  for t in "$@"; do
    t=$(sed -E 's/(^|[[:space:]])#(of|after)\/[^[:space:]]*//g' <<<"$t")
    m=$(grep -oE '\b[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+\b' <<<"$t" | awk 'NR==1')
    [ -z "$m" ] || { echo "pr/${m%#*}/${m##*#}"; return 0; }
    m=$(grep -oE '\b[a-z]{2,4}-[0-9]+\b' <<<"$t" | grep -vxF -- "$own" | awk 'NR==1')
    [ -z "$m" ] || { echo "after/$m"; return 0; }
  done
}

# suggest [--json] -- the Candidates list: every open agent-lane row (and every row a worker takes)
# of each project from dev up with a repo, in each DISPATCH_PROFILES profile (the list `run` reads), in RANK_JQ order. Each
# carries `why`; `auto`, whether a worker in workers.json takes it (widening one is a line there);
# `verdict`, the latest under this policy for this text, or `unjudged`; `held`, whether an active
# queue item holds its area (never on a row judged tier 3, which no area holds); and `blocked`, every counted reason it would not start (nobody_why,
# a gate not yet clear (gate_wait), size, the judge's skip, a held area; a row whose gates cleared
# reads neither size nor skip, as picks does not), with `active` on a row no worker takes when its repo moved
# in the last day. Display only: it never judges, claims or queues. `--write` stores it for the hub
# Candidates fold (candidates_write); each real `run` does that.
cmd_suggest() {
  local cands
  load_gates; load_pool_idle
  cands=$(SUGGEST=1 VERDICTS=/dev/null cmd_candidates)
  [ -n "$cands" ] || { [ "${1:-}" = --json ] || echo "suggest: no open agent row"; return 0; }
  jq -sc --argjson triage_queued "$(triage_queued_json "$cands")" --arg sig "$(policy_sig)" --argjson games "$(game_areas <<<"$cands")" --argjson prules "$(policy_rules)" --slurpfile v <(latest_verdicts) \
    --argjson busy "$(queue_areas | jq -Rsc 'split("\n") | map(select(length > 0) | ascii_downcase)')" "$RANK_JQ$ROW_JQ"'
    ($v | map({key: ([.project, .lane, .key] | tostring), value: .}) | from_entries) as $by
    | map(. as $c | $by[[.project, .lane, .key] | tostring] as $d
      | . + {auto: (.worker != ""), area: row_area($d; $games), stale: ($d != null and $d.verdict != "failed" and $d.policy != $sig),
             verdict: (if $d == null then "unjudged" elif $d.verdict == "failed" then "failed"
                       elif ($d | usable($prules) | not) or ($d | holds($c) | not) then "unjudged"
                       elif ($d | red_unclear($c)) then "dispatch" else $d.verdict end)}
      | . + {held: (.area != "" and $d.tier != 3 and .tier != 3 and ("\(.project | ascii_downcase)/\(.area)" as $a | $busy | index($a)) != null),
             size: eff_size($d), reason: ($d.reason // "")})
    | map(. + {blocked: [(.off // empty), (.nobody // empty), (if .plan then "waits on a plan" else empty end), (.gate_wait // empty),
        (if triage_queued then "fleet-bench triage queues it" else empty end),
        (if (.gated | not) and (.size | IN("L", "XL")) then "size/l: too big for a pick" else empty end),
        (if ((.gated | not) and .verdict == "skip") or .verdict == "failed" then "judge: \(.verdict)\(if .reason != "" then ", \(.reason)" else "" end)" else empty end),
        (if .held then "area held by a queue item" else empty end)]})
    | rank | .[]' <<<"$cands" |
    if [ "${1:-}" = --json ]; then cat; else
      jq -r '"\(if .auto then "auto" else "man " end)  \(.verdict | .[0:8] | . + " " * (8 - length))  \(.project) \(.key)  [\(.why)]\(if (.blocked | length) > 0 then "  blocked: \(.blocked | join("; "))" else "" end)"'
    fi
}

# candidates_write -- `suggest --write`: the snapshot the hub Candidates fold reads, so no view pays a
# live suggest (55s on 1,600 rows, 2026-11-09). Written whole or not at all: a failed read, or an
# empty one while notes does not answer (suggest reads that as no rows), leaves the last one
# standing, and the fold's `as of` shows its age. An empty read with notes up is an empty list.
candidates_write() {
  local why=
  mkdir -p "${CANDIDATES%/*}"
  if ! cmd_suggest --json > "$CANDIDATES.$$"; then why="suggest failed"
  elif [ ! -s "$CANDIDATES.$$" ] && ! notes projects --stats --json >/dev/null 2>&1; then why="notes did not answer"
  fi
  if [ -z "$why" ]; then mv -f "$CANDIDATES.$$" "$CANDIDATES"; return 0; fi
  rm -f "$CANDIDATES.$$"; say "suggest --write: $why, the candidates snapshot is left as it was"; return 1
}

# latest verdict per row, as JSON lines, of those in force (in_force): a row its failures hold reads
# `failed`, and one whose failure expired its verdicts reads none until it is judged again. An
# `error` record does not replace an earlier verdict: a call that failed or named no rule says
# nothing about the row, so its stale-but-usable verdict stays and the row is judged again
# (judged_keys skips errors); with no other, the error shows.
latest_verdicts() {
  [ -f "$VERDICTS" ] || return 0
  jq -cRn --argjson tries "$DISPATCH_FIX_TRIES" --arg cut "$(skip_cut)" "$IN_FORCE_JQ"'[inputs | fromjson? | objects] | group_by([.project, .lane, .key])[]
    | in_force($tries; $cut) | ((map(select(.verdict != "error")) | last) // last) | values' "$VERDICTS" 2>/dev/null
}

# legal_pr_verdict <project> <lane> <key> -- rc 0 when the row drafts a site's privacy or terms pages: its latest verdict
# is a dispatch under policy.md's legal-pr rule, or its earlier item (a restart after a `failed` verdict finds none in
# force) carries the tag. promote tags its item `legal-pr`, item_brief runs that PR-only and parks the PR for the
# human, who approves the text before it merges (ask VrW5JU, ar-7194).
legal_pr_verdict() {
  agent-queue show "$3" --json 2>/dev/null | jq -e '(" " + (.tags // "") + " ") | contains(" legal-pr ")' >/dev/null 2>&1 ||
    latest_verdicts | jq -e --arg p "$1" --arg l "$2" --arg k "$3" \
      'select(.project == $p and .lane == $l and .key == $k and .verdict == "dispatch" and .rule == "legal-pr")' >/dev/null
}

# judge_failed -- the words a pass whose judge failed carries, with the judge's own reason.
judge_failed() { printf 'could not judge the new rows%s' "${JUDGE_WHY:+ ($JUDGE_WHY)}"; }

cmd_report() {
  latest_verdicts | jq -r --arg sig "$(policy_sig)" '[.verdict, .size // "-", (.tier // "-" | tostring),
      .project, .lane, .area // "-", .key, (.reason // "") + (if .verdict != "failed" and .policy != $sig then " (stale: policy changed)" else "" end)] | @tsv' |
    sort | awk -F'\t' '{ printf "%-9s %-2s t%-2s %-16s %-6s %-12s %s\n           %s\n", $1, $2, $3, $4, $5, $6, substr($7, 1, 90), $8 }'
}

# cmd_verdicts -- latest_verdicts, each with plan: true when it is a skip by one of
# DISPATCH_PLAN_RULES (a row skip_exits sends for a plan); fleet-bench's next_up_blocked reads it
cmd_verdicts() {
  latest_verdicts | jq -c --arg rules "$DISPATCH_PLAN_RULES" \
    '($rules | split(" ") | map(select(. != ""))) as $r | . + {plan: (.verdict == "skip" and ((.rule // "") | IN($r[])))}'
}
