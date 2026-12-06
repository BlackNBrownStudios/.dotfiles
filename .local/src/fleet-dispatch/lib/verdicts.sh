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

# human_exit <profile> <project> <body> <requested> <gated>: where a row a human rule skips goes: the
# human sheet when it was asked for, is #high or above, or gates another row; else improvements.md.
# Health work (a stage criterion, a missing test, a CI/perf/alert fault with a number) is no
# nice-to-have: `notes improve --check` says so with exit 3, and a person must act on it (ar-5401).
human_exit() {
  local prof="$1" p="$2" body="$3" req="$4" gated="$5" rc=0
  if [ "$req" = true ] || [ "$(prio_text_rank "$body")" -le "$PRIO_DEFAULT_RANK" ] || [ -n "$gated" ]; then echo sheet; return; fi
  body=$(sheet_body "$body")
  np "$prof" improve "$p" --check -- "$body" >/dev/null 2>&1 || rc=$?
  if [ "$rc" = 3 ]; then echo sheet; else echo improve; fi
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

# exits_size_state -> {rows: {"<project>\t<row>": {failed, exit}}, sent: {"<row>": true}} from the raw
# verdicts, empty maps without them: latest_verdicts drops a failed row's earlier lines, its recorded exit
# among them. sent names each row id any pass sent to inbox-plan (a plan exit on record, in any project:
# a rehome keeps the id and starts a new project's verdicts).
exits_size_state() {
  [ -f "$VERDICTS" ] && jq -cRn '[inputs | fromjson? | objects | select(.lane == "agent")]
    | {rows: (group_by([.project, .key])
        | map({key: "\(.[0].project)\t\(.[0].key)", value: {failed: ((last | .verdict) == "failed"),
            exit: ((map(select(.verdict != "failed" and .verdict != "cleared")) | last // {}) | .exit)}}) | from_entries),
       sent: (map(select(.exit == "plan") | {key: (.key | tostring), value: true}) | from_entries)}' "$VERDICTS" 2>/dev/null \
    || echo '{"rows": {}, "sent": {}}'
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
# when it changes. Its `planned` field is false: a plan exit is never taken.
HUMAN_ROW_JQ='def human_skip_row($d; $n): if $d == null then empty else
  "\(.profile)\t\(.project)\t\(.id)\t\($d.line // "-")\t\($d.dsig // "-")\t\(details_json($n))\t\($d.rule)\t\(.requested == true)\tfalse\t\($d | tojson)\t\(.raw)" end;
'
# TOO_BIG_JQ: too_big_row($parents; $elig; $ss) -> this agent row takes the too-big plan exit with no verdict: sized L or XL, not an
# epic or a parent, in a project the judge covers, no failed session, no #after/ or #pr/ gate, and no exit on record but a spent
# plan (the row now has its goal, the `planned` of ROW_JQ).
TOO_BIG_JQ='def too_big_row($parents; $elig; $ss): ((.size // "") | ascii_downcase | IN("l", "xl")) and (.type // "") != "epic"
  and ($parents[.id] | not) and (.project as $pj | $elig | index($pj)) != null
  and (($ss.rows["\(.project)\t\(.id)"].failed // false) | not)
  and (any((.tags_cased // .tags // [])[]?; startswith("after/") or startswith("pr/")) | not)
  and (($ss.rows["\(.project)\t\(.id)"].exit == null) or ($ss.rows["\(.project)\t\(.id)"].exit == "plan" and planned));
'
# skip_exits [--dry-run] -- give each open agent row whose latest verdict is a skip, still current
# for the row's text, the exit its rule names (policy.md "Always skip"), so no skip parks a row.
# A check(epics) row takes none: reconcile_epics queues its verify item, the judge never needs to.
# Nor does a row fleet-triage triage filed by key (BOARD_KEY_ERE: check(watch), check(alert), fix(hold) and
# the rest): triage's route (agent or human:<sheet>) is the one writer of its lane, and a sheet exit
# here was undone by triage on its next pass, an add and a drop on every pass (ar-6265: board-chain).
# A keyed red that needs a person gets a human:<sheet> route in triage-routes, not an exit here.
#  - plan (DISPATCH_PLAN_RULES): tag it #plan, and #go beside it on a #requested row (the judge asked
#    for this plan, not the person, so inbox-plan does not hold it for their review), while fewer than
#    DISPATCH_PLAN_BACKLOG #plan rows are open, then kick inbox-plan; its plan splits or rewrites the
#    row, so the judge reads it again with the plan. A row the rest wait behind keeps its verdict and
#    is tagged on a later pass. A row inbox-plan already planned (a `goal:` detail) that the judge,
#    reading that plan, still skips by such a rule is held (below): a second plan would not help. One
#    still skipped `too-big` takes the ask exit instead: an L row nobody splits is a decision, never a
#    silent hold (ar-7215), and a decision is an ask, not a sheet row (ar-7699).
#  - human (DISPATCH_HUMAN_RULES): a rule names a person only when the judge also set agent_only false
#    and named a capabilities.md key in `capability` (skip_exit_pick); one naming a decision class
#    (DISPATCH_HUMAN_CLASSES) takes the ask exit, and any other such skip, one recorded before the field
#    among them, takes the plan exit instead, then is held. An #urgent, #high,
#    #normal, bare or #requested row a person is needed for is filed on the human sheet
#    (file_row human), a #low one kept in improvements.md (`notes improve`) unless an open row gates
#    #after/ on it (then the sheet, whose row follow_moved_gates moves that gate to in the same pass), its #worker/ tag off
#    so no worker takes it there; then the agent row is dropped with a --why naming where it went.
#    An open item's unlinked story row (its `item: <slug>` names an item with no row, story_exit) takes
#    `link` instead: linked and started where it is, since a drop leaves that item with no row (ar-7563); a link
#    that fails takes its human or ask exit after all, so no row sits on the board with no exit.
#  - ask: a decision dispatch cannot make (above) stays on the agent board, gated #ask/<id>/start on one
#    gate ask (skip_ask): start or drop, which the judge of asks answers by policy before any reaches the
#    human. start clears the gate and picks takes the row as committed work, drop settles it
#    (settle_answered_gates). A row human_exit would keep in improvements.md (#low) goes there instead, as before.
#    The ask's id rides on the exit record as `ask`.
#  - hold: a row no person is needed for (a plan or waits skip with its plan made, other than too-big, or a human rule whose
#    verdict names no person) never reaches the human sheet or improvements.md. It stays on the
#    agent board with its exit recorded as `hold`, so a pass does not take it again; a text edit or a new
#    policy judges it afresh (ar-5968: "rows do not come in aggressively", 2026-11-25).
#  - waits: gated #after/<row> on the first open row its verdict's reason, else its text, names (its
#    own id and #of/ links aside) or #pr/<owner>/<repo>/<N> on a PR named so, when the judge read the
#    rest of it as one it would start (S or M, clear, agent-only, one area): a cleared gate starts a
#    row with no verdict. Any other waits skip takes the plan exit.
#  - kind: a row of a kind kinds.json turns off (epic aside, and not a parent) never reaches the judge,
#    so with no verdict it takes the human exit, as rule `kind`: no worker or judge reads it on the lane.
#  - size: a row sized L or XL (`#size/`) takes the plan exit as rule `too-big` whatever the judge has
#    said or not yet said (it judges only the rows a pass reaches, and one no worker takes never gets there):
#    a skip that names a human rule or a gate keeps its own exit. Not an epic, a parent, a row gated
#    #after/ or #pr/, one whose session failed, one in a project the judge does not cover, or one whose
#    verdict already carries another exit. A sized row inbox-plan planned (a `goal:` line, and a plan exit
#    on record for its id) that is still L takes the ask exit, as a planned too-big skip does, whatever
#    verdict or rehome came after that plan: the planner only wrote the same plan again (ar-5230: 15 of 46
#    inbox-plan misses in a week). A goal a person wrote, with no plan exit on record, still plans.
#  - human-merge: a row no worker takes whose text names a DISPATCH_T3_SKIP word (nobody_why's "tier3
#    skip") is never judged, since t3_rows leaves it out, so with no verdict it takes the human exit as rule
#    `human-merge`: the human-merge list never starts unattended, and on the agent lane such a row stalled
#    its sprint for good (ar-4527: ucp-2700 on "dns"). Not an epic, a parent, a failed row, one in a
#    project the judge does not cover, one with an exit on record but a spent plan, or one with a gate not
#    yet clear (it waits on that). It goes first: before a judge's skip, which no worker could act on and
#    which may predate the word, and before the size exit, so a sized row with such a word reaches the person. With no worker table (every row would read as one no worker takes) or no gate
#    read, that pass gives no such exit.
#  - A human-lane row the judge skips (the `board` worker reads both lanes) takes `hold` whatever the rule: it
#    is already on the person's sheet, so no other exit has anywhere to send it, and the hold keeps its skip
#    from expiring (DISPATCH_SKIP_TTL_HOURS), so the judge reads it again only when it changes. An epic and a
#    parent are never judged, and a row with no id yet (the feed has none to key it by) takes none. Moving it back to the inbox is the drain's step, not an exit (ar-7225).
# Each exit taken appends the verdict again with `exit` (and `exit_at`) to verdicts.jsonl, so counting
# exits is a jq query, and that latest verdict, carrying its exit, is not taken again. At most
# DISPATCH_EXIT_MAX exits a pass (0 is no cap), so a backlog of skips drains over passes, not in one. A
# row already started is left alone. --dry-run writes
# nothing and prints `<exit> TAB <project> TAB <id> TAB <rule>` per row (`plan-wait` for a plan row
# past the room), then the counts. Sets PLAN_TAGGED, EXITS_TAKEN and EXITS_HELD.
skip_exits() {
  local dry='' follow='' board rows room p prof id raw line dsig dj rule req prio planned d e pick body why where gate hm
  local -a add det
  local -A ids=() n=() gated=()
  case "${1:-}" in
    '') ;;
    --dry-run) dry=1 ;;
    *) say "usage: fleet-dispatch exits [--dry-run]"; return 2 ;;
  esac
  PLAN_TAGGED=0 EXITS_TAKEN=0 EXITS_HELD=0
  board=$(notes board --json 2>/dev/null) || { say "skip_exits: notes board --json failed"; return 0; }
  human_merge_set "$board"; hm=$HM
  room=$(jq -r "$ROW_JQ"'[.rows[]? | select(plan_tagged)] | length' <<<"$board")
  room=$(( DISPATCH_PLAN_BACKLOG - ${room:-0} ))
  while IFS= read -r id; do [ -z "$id" ] || ids[$id]=1; done < <(jq -r '.rows[]? | select(.id != null) | .id' <<<"$board")
  # gated[<row id>]: an open row waits on it (#after/), so its exit must leave a row for that gate to
  # follow (follow_moved_gates); improvements.md leaves none, and the gate would read dead (ar-1380).
  while IFS= read -r id; do [ -z "$id" ] || gated[$id]=1; done < <(jq -r '.rows[]? | select(.state == "open" or .state == "doing")
    | (.tags_cased // .tags // [])[] | select(startswith("after/")) | .[6:]' <<<"$board")
  # A row of a kind fill turns off (KIND_ON: kinds.json under its live kinds.*.enabled settings; not epic) never
  # reaches the judge, so it has no verdict: it takes the human exit as rule `kind`, its line `-` (no verdict to
  # hold), unless it is a parent or its latest verdict already carries an exit, of any rule (a drop that failed).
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
    | ($v | map(select(.lane == "agent" and .exit != null))
       | map({key: "\(.project)\t\(.key)", value: true}) | from_entries) as $gone
    | $ssf[0] as $ss
    | ($off | split(" ") | map(select(. != "") | {key: ., value: true}) | from_entries) as $off
    | (.open_of // error("notes board --json has no open_of (an old notes? notes-bootstrap --build-only)")) as $parents
    | .rows[]? | select(.state == "open" and .id != null and (plan_tagged | not) and "\(.type)(\(.area))" != "check(epics)"
        and (bench_keyed | not) and (.lane == "agent" or (.lane == "human" and (.type // "") != "epic" and ($parents[.id] | not))))
    | $by["\(.project)\t\(.lane)\t\(.id)"] as $d
    | if .lane == "human" then human_skip_row($d; $n) elif $hm["\(.project)\t\(.id)"] != null and (.type // "") != "epic" and ($parents[.id] | not)
          and (.project as $pj | $elig | index($pj)) != null
          and (($ss.rows["\(.project)\t\(.id)"].failed // false) | not)
          and ($ss.rows["\(.project)\t\(.id)"].exit | IN(null, "plan")) then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\thuman-merge\t\(.requested == true)\tfalse\t\({project, lane: "agent", key: .id, verdict: "skip", rule: "human-merge", reason: "its text names \($hm["\(.project)\t\(.id)"]), on the human-merge list (DISPATCH_T3_SKIP)", at: $at, policy: $sig} | tojson)\t\(.raw)"
      elif $d != null then
        "\(.profile)\t\(.project)\t\(.id)\t\($d.line)\t\($d.dsig // "-")\t\(details_json($n))\t\($d.rule)\t\(.requested == true)\t\(planned)\t\($d | tojson)\t\(.raw)"
      elif $off[.type // ""] and ($parents[.id] | not) and ($gone["\(.project)\t\(.id)"] | not) then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\tkind\t\(.requested == true)\tfalse\t\({project, lane: "agent", key: .id, verdict: "skip", rule: "kind", reason: "kind \(.type) is off", at: $at, policy: $sig} | tojson)\t\(.raw)"
      elif too_big_row($parents; $elig; $ss) then
        "\(.profile)\t\(.project)\t\(.id)\t-\t-\t\(details_json($n))\ttoo-big\t\(.requested == true)\t\(planned and $ss.sent[.id] == true)\t\({project, lane: "agent", key: .id, verdict: "skip", size: (.size | ascii_upcase), rule: "too-big", reason: "row is size \(.size | ascii_upcase)", at: $at, policy: $sig} | tojson)\t\(.raw)"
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
    case "$e" in human | ask) e=$(story_exit "$p" "$id" "$board") || e=$(off_exit "$pick" "$prof" "$p" "$body" "$req" "${gated[$id]-}") ;; esac
    if [ "$e" = plan ] && [ "$room" -le 0 ]; then
      [ -z "$dry" ] || { printf 'plan-wait\t%s\t%s\t%s\n' "$p" "$id" "$rule"; n[plan-wait]=$(( ${n[plan-wait]:-0} + 1 )); }
      continue
    fi
    if [ -n "$dry" ]; then
      printf '%s\t%s\t%s\t%s\n' "${gate:-$e}" "$p" "$id" "$rule"
      n[$e]=$(( ${n[$e]:-0} + 1 )); [ "$e" != plan ] || room=$(( room - 1 ))
      continue
    fi
    [ "$e" = hold ] || [ "$DISPATCH_EXIT_MAX" = 0 ] || [ "$EXITS_TAKEN" -lt "$DISPATCH_EXIT_MAX" ] || break
    [ "$e" != link ] || story_link "$prof" "$p" "$id" "$board" || e=$(off_exit "$pick" "$prof" "$p" "$body" "$req" "${gated[$id]-}")
    why=$(exit_why "$rule" "$planned" "$d")
    case "$e" in
      plan)
        add=(--add plan); [ "$req" = true ] && add+=(--add go)
        np "$prof" ptask "$p" --agent tag "${add[@]}" "$id" >/dev/null 2>&1 || { say "skip_exits: could not tag $p $id for a plan"; continue; }
        PLAN_TAGGED=$(( PLAN_TAGGED + 1 )); room=$(( room - 1 )) ;;
      gate)
        np "$prof" ptask "$p" --agent tag --add "$gate" "$id" >/dev/null 2>&1 || { say "skip_exits: could not gate $p $id #$gate"; continue; }
        e=$gate ;;
      hold) EXITS_HELD=$(( EXITS_HELD + 1 )) ;;
      ask) d=$(ask_exit "$prof" "$p" "$id" "$body" "$rule" "$d" "$board") || continue ;;
      sheet | improve)
        body=$(sheet_body "$body")
        if [ "$e" = sheet ]; then
          mapfile -t det < <(sheet_detail_lines "$rule" "$d")
          where=$(file_row human "$(jq -cn --arg pr "$prof" --arg p "$p" '{profile: $pr, project: $p}')" "$body (agent row $id)" "${det[@]}")
          case "$where" in "not filed"*) continue ;; esac
        else
          np "$prof" improve "$p" --why "$why" -- "$body" >/dev/null 2>&1 || { say "skip_exits: notes improve refused $p $id"; continue; }
          where="kept in $p improvements.md"
        fi
        # Filed is the exit: a drop that fails is said and its exit recorded all the same, so a later pass
        # files no second copy; the agent row stays open for a hand drop.
        if np "$prof" ptask "$p" --agent drop "$id" --why "$where: $why" >/dev/null 2>&1; then
          [ "$e" != sheet ] || [ -z "${gated[$id]-}" ] || follow=1
        else
          say "skip_exits: $p $id is $where, but the agent row would not drop: drop it by hand"
        fi ;;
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
  # The reap's follow_moved_gates ran before this, so a gate on a row sent to the sheet here would read
  # dead until the next pass, and queue-starved trips on it (ar-3172: ucp-3100 on ucp-3099, 2026-11-23).
  # It reads the gates again in a subshell: the pass's copy predates the drop, and a failed read there
  # must not blank the copy the pass's picks use (a moved gate missing from it reads as waiting).
  [ -z "$follow" ] || ( GATES_LOADED=''; follow_moved_gates )
  [ "$PLAN_TAGGED" = 0 ] && return 0
  say "tagged $PLAN_TAGGED for a plan"
  "$HERE/agentctl-inbox-plan" --kick || say "skip_exits: could not start inbox-plan"
}

# exit_why <rule> <planned> <verdict json> -> the why a skip's exit records: on the drop, in improvements.md.
# Each opens "dispatch skipped it" or "dispatch never starts it", which judge-eval's skip_move reads.
exit_why() {
  local r; r=$(jq -r '.reason // ""' <<<"$3")
  if [ "$1" = kind ]; then echo "dispatch never starts it: $r (kinds.json)"
  elif [ "$1" = too-big ] && [ "$2" = true ]; then echo "dispatch skipped it (too-big): inbox-plan planned it and it is still too big for one session, so split it, cut it to S or M, or drop it"
  elif [ "$1" = human-merge ]; then echo "dispatch never starts it: $r"
  else echo "dispatch skipped it ($1): $r"; fi
}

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
# when that is safe, else takes the plan exit; a plan rule takes it; a human rule is a person's act only when
# the judge also set agent_only false and named a capabilities.md key in `capability`; one naming a decision
# class (DISPATCH_HUMAN_CLASSES) takes `ask`, a decision the judge of asks answers by policy first; any other
# (none named, or a verdict recorded before the field) takes the plan exit, so the judge reads it again: on
# 2026-12-03, 214 of the 422 human sheet rows were agent rows a human rule had moved there (plan
# id-like-to-go-fluffy-pelican). A plan exit already spent on the row is `hold`: a second plan would not help,
# and the row stays on the agent board. A too-big row is the exception: still L after its plan, it takes `ask`,
# since an L row nobody splits is a decision, never a silent hold (ar-7215), and not the person's act (ar-7699).
skip_exit_pick() {
  [ "$(jq -r '.lane' <<<"$5")" != human ] || { printf 'hold\t\n'; return; }
  local -n _ids=$1
  local rule=$2 id=$3 body=$4 d=$5 planned=$6 dsig=$7 line=$8 e='' gate='' cap
  if [ "$rule" = waits ]; then
    gate=$(waits_gate "$id" "$(jq -r '.reason // ""' <<<"$d")" "$body")
    if [ -n "$gate" ] && [[ $gate == after/* ]] && [ -z "${_ids[${gate#after/}]:-}" ]; then gate=''; fi
    [ -n "$gate" ] && jq -e '(.size | IN("S", "M")) and .clear == true and .agent_only == true and ((.area // "") != "")' <<<"$d" >/dev/null || gate=''
    if [ -n "$gate" ]; then e=gate; else e=plan; fi
  elif [[ " $DISPATCH_PLAN_RULES " == *" $rule "* ]]; then e=plan
  elif [ "$rule" = kind ] || [ "$rule" = human-merge ]; then e=human
  elif [[ " $DISPATCH_HUMAN_RULES " == *" $rule "* ]]; then
    cap=$(jq -r 'if .agent_only == true then "" else .capability // "" end' <<<"$d")
    if [ -z "$cap" ]; then e=plan
    elif [[ " $DISPATCH_HUMAN_CLASSES " == *" $cap "* ]]; then e=ask
    else e=human; fi
  fi
  [ -n "$e" ] || return 0
  if [ "$e" = plan ] && [ "$planned" = true ]; then
    # a plan made before the verdict that dsig cannot date: the judge may not have read it yet (a
    # sized row has no verdict to read it: its plan is made and the row is still L)
    [ "$dsig" != - ] || [ "$line" = - ] || return 0
    if [ "$rule" = too-big ]; then e=ask; else e=hold; fi
  fi
  printf '%s\t%s\n' "$e" "$gate"
}

# off_exit <pick> <profile> <project> <body> <requested> <gated> -> where a row skip_exit_pick sent `human` or
# `ask` goes: `improve` for a row human_exit keeps in improvements.md (#low, gated on by no row, no health work),
# else `sheet` for a person's act and `ask` for a decision.
off_exit() {
  local w; w=$(human_exit "${@:2}")
  [ "$1" != ask ] || [ "$w" != sheet ] || w=ask
  echo "$w"
}

# ask_gate_row <profile> <project> <row id> <options> <recommend> <why> <context> <question> -> the id of a gate
# ask posted for the agent row, which is gated #ask/<id>/start on it: start clears the gate, so picks takes the row
# as committed work; drop settles it, and any other answer holds it on #hold/row-<id> (settle_answered_gates).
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

# skip_ask <profile> <project> <row id> <body> <rule> <verdict json> <board json> -- the `ask` exit's gate ask
# (ask_gate_row): start the row as it reads now, or drop it. A too-big row's ask carries its plan lines, says a
# split is the parts filed as rows and then drop, and recommends drop, so the judge of asks never starts an
# unsplit L row on a recommendation; a decision's recommends start, and its class makes the ask the human's
# (.config/agent-ask/policy.md "The human's"). Prints the ask id; exits as ask_gate_row.
skip_ask() {
  local text reason cap ctx q rec why
  text=$(sed -E 's/[^ -~]|[#"]//g' <<<"$4" | cut -c1-120)
  reason=$(jq -r '.reason // "" | gsub("[^ -~]|[#\"]"; "") | .[0:300]' <<<"$6")
  if [ "$5" = too-big ]; then
    ctx=$(jq -r --arg p "$2" --arg id "$3" '[.rows[]? | select(.project == $p and .id == $id) | .details[]?] | join("; ")
      | gsub("[^ -~]|[#\"]"; "") | .[0:400]' <<<"$7")
    ctx="$3 is a row on the $2 board: \"$text\". inbox-plan planned it${ctx:+ ($ctx)} and dispatch still reads it as too big for one session${reason:+: $reason}. To split it, file the parts as rows and answer drop."
    q="Start board row $3 as one session, though it is still size L after its plan?"
    rec=drop why="inbox-plan could not cut it below L, and one session on an L row rarely lands; split parts read clearer to the judge"
  else
    cap=$(jq -r '.capability // ""' <<<"$6")
    ctx="$3 is a row on the $2 board: \"$text\". The dispatch judge skipped it ($5) as a $cap decision it cannot make${reason:+: $reason}."
    q="Board row $3 waits on a $cap decision: start it as it reads, or drop it?"
    rec=start why="the rest of the row is agent work; the $cap call is the only step dispatch cannot take"
  fi
  ctx+=" Dispatch holds it until this is answered; any other answer holds it until agent-hold release row-$3."
  ask_gate_row "$1" "$2" "$3" "start=start the row as it reads now, past the judge's skip|drop=drop the row from the board" \
    "$rec" "$why" "$ctx" "$q"
}

# ask_exit <profile> <project> <row id> <body> <rule> <verdict json> <board json> -> the verdict json with the id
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

# sheet_body <body> -> the row's text for the sheet or improvements.md: its #worker/ tag off, so no
# worker takes it there.
sheet_body() { sed -E 's/(^|[[:space:]])#worker\/[^[:space:]]+//g; s/^[[:space:]]+//' <<<"$1"; }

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

# ask_stale_skips [--dry-run] -- an open agent row whose judge skip has stood DISPATCH_STALE_DAYS days
# (the oldest `at` of its trailing run of skip records on the row's current text and details, so an edit starts
# the count again), with no gate, #plan tag or start since, reaches the human or leaves the board: an
# exit `hold` or a skip with no exit is one nothing revisits (ar-2933: 290 of 553 rows past 14 days).
# A row human_exit sends to the sheet (#requested, #normal or above, one an open row gates #after/ on, or health work) gets one
# gate ask, start or drop, and is gated on it (#ask/<id>/start), as ask_failed_rows does: start
# clears the gate and picks takes it as committed work, drop settles it (settle_answered_gates), and
# any other answer holds it on #hold/row-<id>. Any other row (#low) is kept in improvements.md and dropped, the skip as its
# why. Its age never ranks it: priority stays ahead of age (#2232, ask Q6vMPb). An epic, a parent, a
# check(epics) row and a row fleet-triage triage filed by key (bench_keyed: its lane is triage's) are left alone. At most DISPATCH_STALE_MAX rows a
# day, each try a `stale:` line in the log (0 is no cap); DISPATCH_STALE_DAYS 0 is off. --dry-run writes nothing and prints `<ask|drop> TAB
# <project> TAB <id> TAB <rule> TAB <days>` per row, then the counts.
ask_stale_skips() {
  local dry='' board rows ages today prof p id line dsig dj rule req since days tags raw text reason body g e aid rc why n=0
  local -A gated=() c=()
  case "${1:-}" in
    '') ;;
    --dry-run) dry=1 ;;
    *) say "usage: fleet-dispatch stale [--dry-run]"; return 2 ;;
  esac
  [ "$DISPATCH_STALE_DAYS" != 0 ] || return 0
  # the cap is a day's: the `stale:` lines logged today, so a backlog drains over days, not in a morning of asks
  [ "$DISPATCH_STALE_MAX" = 0 ] || [ ! -f "$LOG" ] || n=$(grep -c "^- $(date +%F) [0-9:]* stale: " "$LOG")
  load_gates
  [ -z "$GATES_FAILED" ] || { say "ask_stale_skips: $GATES_FAILED: no stale skip is asked about this pass"; return 0; }
  board=$(notes board --json 2>/dev/null) || { say "ask_stale_skips: notes board --json failed"; return 0; }
  while IFS= read -r id; do [ -z "$id" ] || gated[$id]=1; done < <(jq -r '.rows[]? | select(.state == "open" or .state == "doing")
    | (.tags_cased // .tags // [])[] | select(startswith("after/")) | .[6:]' <<<"$board")
  today=${DISPATCH_TODAY:-$(date +%F)}
  # "<project>\t<key>" -> the day its skip began: the trailing skip records (errors aside) on one line and details
  ages=$( ! [ -f "$VERDICTS" ] || jq -cRn '[inputs | fromjson? | objects | select(.lane == "agent" and .verdict != "error")]
    | group_by([.project, .key]) | map(last as $l | select($l.verdict == "skip")
      | reverse | (map(.verdict == "skip" and .line == $l.line and .dsig == $l.dsig) | index(false) // length) as $k
      | {key: "\($l.project)\t\($l.key)", value: (.[0:$k] | map(.at // empty | .[0:10]) | min)})
      | map(select(.value != null)) | from_entries' "$VERDICTS") || { say "ask_stale_skips: could not read the skip ages in $VERDICTS: no stale skip is asked about this pass"; return 0; }
  [ -n "$ages" ] || ages='{}'
  rows=$(jq -r --argjson prules "$(policy_rules)" --argjson n "$DISPATCH_DETAIL_CHARS" --slurpfile agesf <(printf '%s\n' "$ages") \
      --arg today "$today" --argjson days "$DISPATCH_STALE_DAYS" --slurpfile v <(latest_verdicts) "$RANK_JQ$ROW_JQ"'
    $agesf[0] as $ages
    | ($v | map(select(.lane == "agent" and .verdict == "skip" and usable($prules)))
       | map({key: "\(.project)\t\(.key)", value: .}) | from_entries) as $by
    | (.open_of // error("notes board --json has no open_of (an old notes? notes-bootstrap --build-only)")) as $parents
    | .rows[]? | select(.lane == "agent" and .state == "open" and .id != null and (plan_tagged | not)
        and (.type // "") != "epic" and ($parents[.id] | not) and "\(.type)(\(.area))" != "check(epics)" and (bench_keyed | not))
    | $by["\(.project)\t\(.id)"] as $d | select($d != null)
    | $ages["\(.project)\t\(.id)"] as $s | select($s != null)
    | ((day0($today) - day0($s)) / 86400 | floor) as $age | select($age >= $days)
    | [.profile // "-", .project, .id, ($d.line // "-"), ($d.dsig // "-"), details_json($n), $d.rule, (.requested == true), $s, $age,
       ((.tags_cased // .tags // []) | if length > 0 then join(" ") else "-" end),
       (($d.reason // "") | gsub("[^ -~]|[#\"]"; "") | .[0:300] | if . == "" then "-" else . end), .raw] | map(tostring) | join("\t")' <<<"$board") \
    || { say "ask_stale_skips: could not read the board rows: no stale skip is asked about this pass"; return 0; }
  while IFS=$'\t' read -r prof p id line dsig dj rule req since days tags reason raw; do
    [ -n "$id" ] || continue
    [ "$prof" != - ] || prof=''
    [ "$DISPATCH_STALE_MAX" = 0 ] || [ "$n" -lt "$DISPATCH_STALE_MAX" ] || break
    # a gate of any form (#after/, #pr/, #ask/, #hold/ ...) is something the row waits on, not a skip nobody revisits
    for g in $tags; do [ -z "${GATE_ST[$g]+x}" ] || continue 2; done
    # the skip must still hold for the row as it reads now, else the judge reads it afresh
    [ "$line" = - ] || { row_sig_set "$raw"; [ "$SIG" = "$line" ]; } || continue
    [ "$dsig" = - ] || { detail_sig_set "$dj"; [ "$DSIG" = "$dsig" ]; } || continue
    body=${raw#- \[?\] }; body=${body%%<!--*}; body=${body%"${body##*[![:space:]]}"}
    # a row the sheet would take (asked for, #normal or above, gated on, or health work) is asked about
    e=ask
    [ "$(human_exit "$prof" "$p" "$body" "$req" "${gated[$id]-}")" = sheet ] || e=drop
    [ "$reason" != - ] || reason='no reason recorded'
    if [ -n "$dry" ]; then
      printf '%s\t%s\t%s\t%s\t%s\n' "$e" "$p" "$id" "$rule" "$days"
      c[$e]=$(( ${c[$e]:-0} + 1 )); n=$(( n + 1 ))
      continue
    fi
    # every attempt, done or failed, is a `stale:` log line and counts toward the day's cap, so a row
    # that keeps failing cannot post and cancel an ask on every pass
    n=$(( n + 1 ))
    why="dispatch skipped it ($rule: $reason) for $days days, and nothing revisited it"
    if [ "$e" = drop ]; then
      # as skip_exits' improve exit: kept in improvements.md first, so the drop loses no text
      if ! np "$prof" improve "$p" --why "$why" -- "$(sheet_body "$body")" </dev/null >/dev/null 2>&1; then
        logline "stale: notes improve refused $p agent row $id"; say "ask_stale_skips: notes improve refused $p agent row $id"
      elif np "$prof" ptask "$p" --agent drop "$id" --why "kept in $p improvements.md: $why" </dev/null >/dev/null 2>&1; then
        logline "stale: dropped $p agent row $id to improvements.md, skipped ($rule) since $since"
        echo "dropped $p: $id to improvements.md (skipped $days days, $rule)"
      else
        logline "stale: $p agent row $id is in improvements.md but would not drop"
        say "ask_stale_skips: $p $id is kept in $p improvements.md, but the agent row would not drop: drop it by hand"
      fi
      continue
    fi
    text=$(sed -E 's/[^ -~]|[#"]//g' <<<"$body" | cut -c1-120)
    rc=0
    aid=$(ask_gate_row "$prof" "$p" "$id" "start=start the row as it reads now, past the judge's skip|drop=drop the row from the board" drop \
        "the dispatch judge has passed over it for $days days, and a row still wanted reads clearer rewritten, which the judge reads again" \
        "$id is a row on the $p board: \"$text\". The dispatch judge has skipped it since $since ($rule: $reason), and nothing has planned, gated or started it since. Dispatch holds it until this is answered; any other answer holds it until agent-hold release row-$id." \
        "Keep board row $id, which dispatch has skipped for $days days?") || rc=$?
    case "$rc" in
      0) logline "stale: asked about $p agent row $id, skipped ($rule) since $since: ask $aid"
         echo "asked about $p: $id (skipped $days days, $rule, ask $aid)" ;;
      1) logline "stale: the ask for $p agent row $id did not post" ;;
      *) logline "stale: could not gate $p agent row $id on ask $aid"
         say "ask_stale_skips: could not gate $p agent row $id on ask $aid" ;;
    esac
  done <<<"$rows"
  if [ -n "$dry" ]; then
    for e in "${!c[@]}"; do printf '%s %s\n' "$e" "${c[$e]}"; done | sort | paste -sd' ' | sed 's/^/stale: /'
  fi
  return 0
}

# drain_rows <notes board --json> -> cmd_drain's candidates, a tab line each (profile, project, lane, id, verdict line
# and dsig, details json, details joined, tags, raw): open agent or human rows, not an epic, a parent, a plan, a keyed
# or a #requested row, in a project exits_eligible covers, whose latest usable verdict is a skip with exit hold and,
# on the human lane, a rule that names no person.
drain_rows() {
  jq -r --argjson elig "$(exits_eligible)" --argjson n "$DISPATCH_DETAIL_CHARS" --argjson prules "$(policy_rules)" --slurpfile v <(latest_verdicts) \
      --arg hrules " $DISPATCH_HUMAN_RULES kind human-merge " "$ROW_JQ"'
    ($v | map(select(.verdict == "skip" and .exit == "hold" and usable($prules)
        and (.lane == "agent" or (.rule as $r | $hrules | contains(" \($r) ") | not))))
      | map({key: "\(.project)\t\(.lane)\t\(.key)", value: .}) | from_entries) as $by
    | (.open_of // error("notes board --json has no open_of (an old notes? notes-bootstrap --build-only)")) as $parents
    | .rows[]? | select(.state == "open" and .id != null and (.lane == "agent" or .lane == "human") and (.type // "") != "epic"
        and ($parents[.id] | not) and (plan_tagged | not) and (bench_keyed | not) and (.requested != true)
        and (.project as $pj | $elig | index($pj)) != null)
    | $by["\(.project)\t\(.lane)\t\(.id)"] as $d | select($d != null)
    | "\(.profile)\t\(.project)\t\(.lane)\t\(.id)\t\($d.line // "-")\t\($d.dsig // "-")\t\(details_json($n))\t\((.details // []) | map(gsub("[\t\n]"; " ")) | join(" | ") | if . == "" then "-" else . end)\t\((.tags_cased // .tags // []) | if length > 0 then join(" ") else "-" end)\t\(.raw)"' <<<"$1"
}

# triage_off -> true only when `agentctl enabled inbox-triage` exits 1 (off, or a malformed override): the
# one switch notes also reads (its stages::triage_off) to file an automated row itself instead of in the
# outbox. An agentctl that cannot run reads on, as in notes.
triage_off() {
  local rc=0
  agentctl enabled inbox-triage >/dev/null 2>&1 || rc=$?
  [ "$rc" = 1 ]
}

# cmd_drain [--dry-run] -- send each row dispatch has judged and holds back to intake: the board's own
# reset, so a row nobody will start does not sit open on a lane (ar-7226). A row is drained when its latest
# verdict still holds for its text and details, is a skip, and carries the exit `hold` (so `exits` has run:
# a skip with no exit yet, a plan tag or an exit to the sheet is not the drain's), in a project the judge
# covers (exits_eligible: a game is off, a draft is not judged), and the row is open, not an epic or a
# parent, carrying no gate tag of any form (GATE_ST: #after/, #pr/, #ask/, #hold/ ...; a failed gate read drains nothing), not a keyed triage row.
# A human-lane row drains only when its rule names no person (DISPATCH_HUMAN_RULES, kind, human-merge): a human-lane skip
# takes `hold` whatever its rule (skip_exit_pick), and a row a person must do belongs on their sheet. Each is dropped with `--why "moved: inbox"`,
# then its text goes to the outbox as `#p:<project> <text> (was <id>)` with no `#agent`, so inbox-triage
# files it again on whichever lane fits and the judge reads it new. The drop goes first: a row both open and
# in the outbox would read as a twin, and a failed outbox line reopens the row. Every row moved is a line of
# `$DIR/drain.tsv` (day, project, lane, id, raw, body, details), the manifest. `notes ptask <p> reopen --why <why> <id>` only reopens the dropped row: the outbox line and the manifest line stay, so a reopened row is never drained again and its outbox line files a twin unless `notes outbox drop` cancels it first.
# Its detail lines ride on the outbox line after ` | ` and in the manifest. A text already in the manifest is
# not drained twice (a trailing ` (was <id>)` from an earlier drain is stripped first, as triage files the row back with it), and a `#requested` row is the person's own want: both stay where they are, so a row
# triage files back and the judge skips again does not cycle. No pass runs it: a person or an item does, once the
# judge's passes have held what they will. Rows still unjudged, picked, running or queued are left.
# While inbox-triage is off (triage_off) nothing reads the outbox, so the drain moves no row (ar-7321).
cmd_drain() {
  local tab=$'\t' key m g dry='' board rows prof p lane id raw line dsig dj body det tags moved=0 failed=0
  local -a flag
  local -A seen=()
  case "${1:-}" in
    '') ;;
    --dry-run) dry=1 ;;
    *) say "usage: fleet-dispatch drain [--dry-run]"; return 2 ;;
  esac
  if triage_off; then say "drain: inbox-triage is off, so nothing reads the outbox and no row is drained"; return 0; fi
  load_gates
  [ -z "$GATES_FAILED" ] || { say "drain: $GATES_FAILED, so no row is drained"; return 1; }
  board=$(notes board --json 2>/dev/null) || { say "drain: notes board --json failed"; return 1; }
  rows=$(drain_rows "$board") || return 1
  while IFS=$'\t' read -r prof p lane id line dsig dj det tags raw; do
    [ -n "$id" ] || continue
    # a gate of any form is something the row waits on, as ask_stale_skips reads it
    for g in $tags; do [ -z "${GATE_ST[$g]+x}" ] || continue 2; done
    [ "$line" = - ] || [ "$(row_sig "$raw")" = "$line" ] || continue
    [ "$dsig" = - ] || [ "$(detail_sig "$dj")" = "$dsig" ] || continue
    body=${raw#- \[?\] }; body=${body%%<!--*}; body=${body%"${body##*[![:space:]]}"}
    body=$(sheet_body "$body"); body=${body//$tab/ }
    while [[ $body =~ ^(.*[^[:space:]])[[:space:]]+\(was\ [^\)\ ]+\)$ ]]; do body=${BASH_REMATCH[1]}; done
    key=$p$tab$body
    [ -z "${seen["$key"]:-}" ] || continue
    if [ -f "$DIR/drain.tsv" ]; then
      m=0; P="$p" B="$body" awk -F'\t' '$2 == ENVIRON["P"] && ("" $6) == ("" ENVIRON["B"]) { f = 1 } END { exit !f }' "$DIR/drain.tsv" 2>/dev/null || m=$?
      [ "$m" != 0 ] || continue
      [ "$m" = 1 ] || { say "drain: cannot read $DIR/drain.tsv; $p $id left as it is"; failed=$(( failed + 1 )); continue; }
    fi
    if [ -n "$dry" ]; then seen["$key"]=1; printf 'drain\t%s\t%s\t%s\n' "$p" "$lane" "$id"; moved=$(( moved + 1 )); continue; fi
    flag=(); [ "$lane" = human ] || flag=(--agent)
    if ! np "$prof" ptask "$p" "${flag[@]}" drop "$id" --why "moved: inbox" </dev/null >/dev/null 2>&1; then
      say "drain: could not drop $p $lane row $id; left as it is"; failed=$(( failed + 1 )); continue
    fi
    if ! np "$prof" outbox add "#p:$p $body (was $id)$([ "$det" = - ] || printf ' | %s' "$det")" </dev/null >/dev/null 2>&1; then
      np "$prof" ptask "$p" reopen --why "drain: the outbox line failed" "$id" </dev/null >/dev/null 2>&1 ||
        say "drain: $p $id is dropped and not in the outbox, and would not reopen: $raw"
      failed=$(( failed + 1 )); continue
    fi
    mkdir -p "$DIR"
    seen["$key"]=1
    if printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date +%F)" "$p" "$lane" "$id" "$raw" "$body" "$det" >> "$DIR/drain.tsv"; then
      moved=$(( moved + 1 ))
    else
      say "drain: $p $id is in the outbox and not in drain.tsv, so triage may send it back: $raw"; failed=$(( failed + 1 ))
    fi
  done <<<"$rows"
  if [ -n "$dry" ]; then printf 'drain: %s\n' "$moved"; return 0; fi
  say "drain: $moved row(s) back to intake, $failed refused"
  [ "$failed" = 0 ]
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
