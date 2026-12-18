# shellcheck shell=bash
# fleet-dispatch lib/verdicts.sh: The judge's model call and its verdict cache, and what a skip does next: route_rows moves each unowned row to its owner, the decision sheet among them (report, verdicts, suggest, route).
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
  # bounded: a numeric setting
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

# judge_work <rows> -> the prompt block that lists, under each numbered row, the DISPATCH_TWIN_TOP queue items of its
# project, active or with outcome `landed` (ok, with a PR) in the last DISPATCH_TWIN_DAYS, whose title (cut to DISPATCH_TWIN_CHARS)
# shares at least DISPATCH_TWIN_MIN percent of its words with the row's (the words and share of notes `similar`), the
# row's own items left out; nothing when no row has one. An ok item with no PR is left out: `agent-queue drop` can
# cite only a live item or a PR. Each row was shown alone, so the judge started rows a queued item or a merged PR already covered:
# 16 of 22 wrong `fits` answers in the 7 days to 2026-12-09 were cancels for a duplicate or an earlier fix (ar-8733).
judge_work() {
  local items titles
  [ "$DISPATCH_TWIN_TOP" -gt 0 ] || return 0
  # bounded: a day count
  items=$({ agent-queue list --json --state active && agent-queue list --json --state done --since "${DISPATCH_TWIN_DAYS}d"; } 2>/dev/null) ||
    { say "judge: could not read the queue, so no row is shown the work near it"; return 0; }
  # Each row's text, then each item's title (else its task's first line), one a line, as the titles the row grammar's
  # home, `notes row parse`, reads out of them: no type, area, hashtag or stamp.
  titles=$(jq -rn --slurpfile rows <(printf '%s\n' "$1") '($rows[] | .text // ""), (inputs | select(type == "object") | .title // (.task // "" | split("\n")[0])) | gsub("[\r\n\t]"; " ")' <<<"$items" |
    notes row parse | cut -f3) ||
    { say "judge: notes row parse failed, so no row is shown the work near it"; return 0; }
  # bounded: a number or a list of rows; one line per queue item
  jq -rn --argjson min "$DISPATCH_TWIN_MIN" --argjson top "$DISPATCH_TWIN_TOP" --argjson chars "$DISPATCH_TWIN_CHARS" --arg days "$DISPATCH_TWIN_DAYS" --slurpfile rows <(printf '%s\n' "$1") --rawfile titles <(printf '%s' "$titles") '
    def words: ascii_downcase | [splits("\\s+") | gsub("^[^a-z0-9]+|[^a-z0-9]+$"; "") | select(length >= 3)] | unique;
    ($titles | split("\n")) as $t | ($rows | length) as $nr | ($rows | map(.project) | unique) as $ps
    | [[inputs | select(type == "object")] | to_entries[] | .value + {title: ($t[$nr + .key] // "")[:$chars]}
       | select((.project | IN($ps[])) and (.state != "done" or .outcome == "landed"))
       | . + {w: (.title | words)} | select(.w | length > 0)] as $items
    | [$rows | to_entries[] | .key as $i | .value.key as $key | .value.project as $p | ($t[$i] // "" | words) as $w
       | [$items[] | select(.project == $p and .slug != $key and .row != "\($p):\($key)" and (.from // "") != "board:\($p):\($key)")
          | ([.w[] | select(IN($w[]))] | length) as $n | select($n > 0)
          | . + {share: ($n * 100 / (($w + .w) | unique | length) | floor)} | select(.share >= $min)]
       | sort_by(-.share, .state == "done") | unique_by(.title | ascii_downcase) | sort_by(-.share, .state == "done") | .[:$top]
       | select(length > 0)
       | "Row \($i + 1):\n" + (map("- \(.slug) (\(if .state == "done" then "landed" else .state end)\(if (.pr // "") != "" then ", " + .pr else "" end)): \(.title)") | join("\n"))]
    | select(length > 0)
    | "\n\n## Queue items near each row (queued, running, in review, or landed in the last \($days) days)\n\n" + join("\n\n")' <<<"$items" ||
    { say "judge: could not match the rows to the queue, so no row is shown the work near it"; return 0; }
}

# judge_ask <rows> <call id> <policy rule ids> <capability names> -- one model call for <rows>; on success sets
# JUDGE_VERDICTS to the reply's verdict lines for <rows> (a rule the policy lacks is an `error` line, a
# capability not among the names is recorded empty;
# a verdict on a row not asked is dropped, so a retry cannot re-record one judged already), else
# JUDGE_WHY to why and returns the call's code (EX_BUDGET for a budget stop). JUDGE_REPLY is the
# reply's head, for the log line of a reply with no verdicts.
judge_ask() {
  local rows n prompt wd out rc err why="" schema=()
  JUDGE_VERDICTS='' JUDGE_REPLY=''
  # Rows are numbered and counted: on 2026-11-07 two 40-row passes came back with 39 verdicts,
  # each dropping one row whole (hc-122, ar-269), and a dropped row is asked for again.
  # The count is of the numbered lines themselves, so the two never disagree. Asking was not
  # enough (2026-11-11, ucp-469 dropped from 41), so the call's schema holds the reply to it too.
  rows=$(jq -c '{project, stage, owner, key, text, tier} + (if (.row_size // "") != "" then {size: .row_size} else {} end)
    + (if (.details // "") != "" then {details} else {} end)' <<<"$1" | awk '{ print NR ". " $0 }')
  n=$(grep -c . <<<"$rows")
  prompt="## Rows to judge

$rows$(judge_acts)$(judge_work "$1")

## Answer

There are $n rows above. Return exactly $n verdicts in the structured output, one per numbered row, in the same order. Copy project, owner and key exactly as given."
  # The call runs in an empty directory: from inside a repo, that repo's Stop hook runs its
  # tests after the answer, and the model's last message becomes a reply to the hook instead
  # of the verdicts (2026-10-27, run from ~/.dotfiles: every pass failed on one row).
  wd=$(scratch_mktemp -d) || why="no scratch dir to run the call in"
  # Claude Code checks the reply against this schema and hands a short one back to the model in
  # the same call, so a dropped row is usually answered there; judge asks once more for the rest.
  if [ -z "$why" ] && [ -n "$DISPATCH_SCHEMA" ]; then
    judge_schema "$n" "$3" "$4" > "$wd/schema.json" || { rm -rf -- "$wd"; why="could not read the schema at $DISPATCH_SCHEMA"; }
    schema=(--schema "$wd/schema.json")
  fi
  [ -z "$why" ] || { JUDGE_WHY=$why; return 1; }
  # shellcheck disable=SC2086 # the command is a word list by design (overridable in tests)
  out=$(cd "$wd" && AGENTCTL_CALL_ID="$2" $DISPATCH_JUDGE_CMD ${schema[@]+"${schema[@]}"} -p "$prompt" 2>"$wd/err")
  rc=$?
  err=$(head -c 200 "$wd/err" | tr '\n' ' ')
  rm -rf -- "$wd"
  if [ "$rc" = "$EX_BUDGET" ]; then JUDGE_WHY="stopped at its budget"; return "$rc"; fi
  if [ "$rc" != 0 ]; then JUDGE_WHY="call failed (exit $rc)${err:+: $err}"; return "$rc"; fi
  # The reply is the schema's one object (SCHEMA in the agent's conf); prose yields no verdicts.
  JUDGE_VERDICTS=$(jq -c '.verdicts[]?' <<<"$out" 2>/dev/null |
    # bounded: one line per policy rule; one cap per rule
    jq -c --arg at "$(date -Iseconds)" --arg sig "$(policy_sig)" --arg call "$2" --argjson rules "$3" --argjson caps "$4" \
      --slurpfile c <(printf '%s\n' "$(jq -sc 'map({k: ([.project, .owner, .key] | tostring), line, dsig})' <<<"$1")") '
      select(type == "object"
        and (.project | type) == "string" and (.owner | type) == "string"
        and (.key | type) == "string" and (.verdict == "dispatch" or .verdict == "skip"))
      | ([.project, .owner, .key] | tostring) as $k | select(any($c[0][]; .k == $k))
      | {project, owner, key, tier, size, area, clear, agent_only, capability: ((.capability // "") as $cap | if any($caps[]; . == $cap) then $cap else "" end), verdict, rule, reason, at: $at,
         policy: $sig, line: ([$c[0][] | select(.k == $k) | .line] | first),
         dsig: ([$c[0][] | select(.k == $k) | .dsig] | first), judge_call: $call}
      | . as $v | if any($rules[]; . == $v.rule) then $v
        else {project, owner, key, verdict: "error", reason: "rule \(.rule // "" | tojson) is not in the policy",
              at, policy, line, judge_call} end')
  [ -n "$JUDGE_VERDICTS" ] || { JUDGE_WHY="the reply had no verdicts"; JUDGE_REPLY=${out:0:200}; }
}

# judge_schema <n> <policy rule ids> <capability names> -> the conf's schema held to <n> verdicts, each `rule`
# one of the policy's ids and each `capability` one of the names. The rule enum: "(stage)" (now stage-limit),
# copied with the policy's parentheses, was an error verdict on 2026-11-14 that kept runner-score red for a day.
judge_schema() {
  # bounded: a number, flag or timestamp; one line per policy rule; one cap per rule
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
  jq -c --slurpfile got <(printf '%s\n' "$(jq -sc 'map([.project, .owner, .key] | tostring)' <<<"$2")") \
    'select(([.project, .owner, .key] | tostring) as $k | any($got[0][]; . == $k) | not)' <<<"$1"
}

# size_back <candidates> <verdicts> -- tag each unsized row (with an id) the judge sized with that
# `#size/`, so the row is the one size store (the human's choice, ask Q0lKDF). The verdict is then
# recorded again for the row's new text, which differs only by that tag, so it is not judged twice.
size_back() {
  local prof p lane key s raw flag
  while IFS=$'\t' read -r prof p lane key s; do
    flag=(); [ "$lane" = agent ] && flag=(--owner agent)
    np "$prof" ptask "$p" "${flag[@]}" tag --add "size/$s" "$key" >/dev/null 2>&1 || { say "size_back: could not tag $p $key size/$s"; continue; }
    raw=$(row_line "$prof" "$p" "$lane" "$key")
    [ -n "$raw" ] || continue
    jq -c --arg p "$p" --arg l "$lane" --arg k "$key" --arg line "$(row_sig "$raw")" \
      'select(.project == $p and .owner == $l and .key == $k) | . + {line: $line}' <<<"$2" >> "$VERDICTS"
  done < <(jq -r --slurpfile c <(printf '%s\n' "$1") '
    ($c | map({key: ([.project, .owner, .key] | tostring), value: .}) | from_entries) as $by
    | $by[[.project, .owner, .key] | tostring] as $r
    | select($r != null and ($r.row_size // "") == "" and .verdict != "error"
        and ((.size // "") | IN("S", "M", "L")) and (.key | test("^[a-z]{2,4}-[0-9]+$")))
    | [$r.profile, .project, .owner, .key, (.size | ascii_downcase)] | @tsv' <<<"$2")
}

# verdict_errors <rows> <reason> <call id> -- an `error` verdict line for each row. judged_keys
# skips errors, so the next pass judges those rows again.
verdict_errors() {
  [ -n "$1" ] || return 0
  jq -c --arg r "$2" --arg call "$3" --arg at "$(date -Iseconds)" --arg sig "$(policy_sig)" \
    '{project, owner, key, verdict: "error", reason: $r, at: $at, policy: $sig, line, judge_call: $call}' <<<"$1"
}

# exits_eligible -> JSON array of the projects the judge covers (cmd_candidates: a stage from dev on; a draft is left out on purpose, so its plain rows keep their rows and its rollup row, sized m, takes no size exit; not on
# DISPATCH_OFF_PROJECTS), which take_approved_rows keeps to.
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

# sheet_row <profile> <project> <row id> <row body> [detail line]... -- hand the agent row to the human: `ptask owner`
# retags it #owner/human in place, its id kept (so a row gated #after/ on it still is), with each detail line (the
# capability that says why it is the human's) added to its brief, then its #worker/ tags come off, so no worker takes
# it (ar-7683). rc 1 when notes would not retag it.
sheet_row() {
  local prof=$1 p=$2 id=$3 body=$4 g
  local -a dargs=()
  shift 4
  for g in "$@"; do dargs+=(--detail "$g"); done
  np "$prof" ptask "$p" owner "$id" human "${dargs[@]}" >/dev/null 2>&1 || return 1
  for g in $(grep -oE '(^|[[:space:]])#worker/[^[:space:]]+' <<<"$body" | tr -d ' #'); do
    np "$prof" ptask "$p" tag --remove "$g" "$id" >/dev/null 2>&1 || true
  done
}

# The decision sheet (plan naur P4, ar-7826): every agent row only the human can decide is one line on its board's
# one open sheet, an approval ask (never judged) that offers start, sheet or leave per line and never drop, since only
# the human drops a row (notes ptask drop). SHEET_Q opens its question, which is how a reader tells a sheet from any
# other ask. A row on it is gated #ask/<sheet>/line, a gate no answer clears (line is no option), so every answer is
# settled line by line (settle_sheet_line), never by ask_pending's one answer for every row. A project dispatch does
# not list (unlisted_projects), is off (DISPATCH_OFF_PROJECTS) or holds a row that is not core work (DISPATCH_CORE_PROJECTS)
# is one line for all those rows, each gated #ask/<sheet>/project (project_join): start the project, or its rows go to
# its Inbox, recommending leave, or inbox when no row has a brief (plan mighty-dawn P14, show-me-all-347 P6).
# agent-ask's batch reads SHEET_Q too, to never park a sheet (fleet src/ask/due.rs; agent_ask_standing_batch.bats fails when the two drift).
SHEET_Q='Decision sheet:'
SHEET_OPTS='recs=take each line'"'"'s recommendation, in brackets after its row id|start-all=an agent starts every row as it reads, your answer the approval|sheet-all=every row moves to your human sheet|leave-all=every row stays on the agent board as it is, and is not asked again'
SHEET_CTX='Decision sheet terms: a line is one agent-board row only you can decide; start = an agent starts it as it reads, your answer the approval; sheet = it moves to your human sheet; leave = it stays on the agent board and no sheet asks about it again. Pick one option for every line, or name lines first, like "gm-4 sheet, gm-9 leave, rest recs"; a line your answer does not name goes on the next sheet. Only you drop a row: "gm-4 drop", or notes ptask drop. A project line (a project name, then "project" and its recommendation) is every row of a project dispatch does not list, has switched off or runs core work only on: "<project> start" = you start the project (its lab stage, its checkout, or its switch back on) and dispatch takes its rows; "<project> inbox" = its rows leave the agent board for the project Inbox, each "reopen <id>" to take it back; leave and sheet act on each of its rows, and recs takes its recommendation. Lines:'
# sheet_open <profile> <project> <board json> -> the sheets the board may have open: each ask an open agent row of
# that project and profile is gated #ask/<id>/line or #ask/<id>/project on. Only sheet_put writes such a gate, and
# agent-ask line refuses an ask that is no longer pending, so sheet_put tries each in turn. The rows' gates are the
# record; there is no store of its own.
sheet_open() {
  jq -r --arg p "$2" --arg pf "$1" '[.rows[]? | select(.project == $p and (.profile // "") == $pf and .owner == "agent" and .state == "open")
    | (.tags_cased // .tags // [])[] | select(test("^ask/[A-Za-z0-9_-]+/(line|project)$")) | split("/")[1]] | unique[]' <<<"$3" 2>/dev/null
}

# sheet_join <profile> <project> <row id> <recommendation> <line text> <board json> [old gate] -- put the row on its
# board's one open decision sheet as a line of its own (sheet_put, gate #ask/<sheet>/line). <recommendation> is start,
# sheet or leave, and may carry ", capability: <key>" (which step is the person's, kept for the move to the human lane).
sheet_join() {
  sheet_put "$1" "$2" line "$3 ($4): $(sheet_text "$5")" "$6" "${7:-}" "$3"
}

# project_join <profile> <project> <why> <board json> <recommendation> <row id>... -- the rows a project line decides
# (ROW_STATE_JQ on_line), one line on its board's open decision sheet (sheet_put, gate #ask/<sheet>/project): start the
# project or send its rows to its Inbox. <recommendation> is leave or inbox, which recs takes (sheet_pick).
project_join() {
  local prof=$1 p=$2 why=$3 board=$4 rec=$5 ids
  shift 5
  # The gates carry every row; the line names at most DISPATCH_PROJECT_LINE_IDS of them, so a big project stays one short line.
  ids="${*:1:DISPATCH_PROJECT_LINE_IDS}"; [ $# -le "$DISPATCH_PROJECT_LINE_IDS" ] || ids+=" and $(( $# - DISPATCH_PROJECT_LINE_IDS )) more"
  sheet_put "$prof" "$p" project "$p (project, $rec): rows $ids: $(sheet_text "$why")" "$board" "" "$@"
}
DISPATCH_PROJECT_LINE_IDS=${DISPATCH_PROJECT_LINE_IDS:-12}   # mechanism: how long one sheet line reads, no dispatch policy

# project_lines <board json> -- route_rows' `project` rows (its proj_ids, proj_why and proj_rec), one project_join a
# project, recommending inbox only when every row does (no row has a brief), else leave; a project whose line did not go in takes its rows off
# route_rows' moved count.
project_lines() {
  local k
  local -a ids
  for k in "${!proj_ids[@]}"; do
    read -r -a ids <<<"${proj_ids[$k]}"
    if project_join "${k%%/*}" "${k#*/}" "${proj_why[$k]}" "$1" "${proj_rec[$k]}" "${ids[@]}"; then
      logline "route: project ${k#*/} agent rows ${ids[*]} on one decision-sheet line (${proj_why[$k]})"
    else
      say "route: ${k#*/} agent rows ${ids[*]} did not join one line on its board's decision sheet"
      moved=$(( moved - ${#ids[@]} ))
    fi
  done
}

# sheet_text <text> -> a line's text: plain ASCII, no tag, at most 240 characters.
sheet_text() { tr -cd ' -~' <<<"$1" | sed -E 's/(^| )#[^ ]+//g; s/  +/ /g' | cut -c1-240; }

# sheet_put <profile> <project> <kind> <line> <board json> <old gate> <row id>... -- one line on the board's one open
# decision sheet (agent-ask line), else a new sheet with it as the first line, each row gated #ask/<sheet>/<kind>,
# <old gate> off in the same write. The gates go on before the line, so a row the board will not gate leaves no line
# on any sheet; a gate on a sheet that closed before its line went in reads dead, and the next settle puts the row on
# the next sheet. The caller declares `local -A sheet_of=()`, which keeps the sheet each <profile>/<project> joined
# this run, since <board json> was read before it: sheet_put writes the sheet id there and prints nothing. Called in
# $(...), it would lose that, and each line would open a sheet of its own. rc 1 when no sheet takes the line or a row
# cannot be gated (sheet_gate_all: then no row keeps this line's gate); a new sheet left with no row is cancelled.
sheet_put() {
  local prof=$1 p=$2 kind=$3 line=$4 board=$5 gate=$6 aid a rc lo
  shift 6
  lo=$(sheet_line_opts "$kind" "$p")
  for a in ${sheet_of[$prof/$p]:-} $(sheet_open "$prof" "$p" "$board"); do
    sheet_gate_all "$prof" "$p" "ask/$a/$kind" "$gate" "$@" || return 1
    gate=ask/$a/$kind rc=0
    agent-ask line ${lo:+--options "$lo"} "$a" "$line" </dev/null >/dev/null 2>&1 || rc=$?
    [ "$rc" != 0 ] || { sheet_of[$prof/$p]=$a; return 0; }
    # 1: that sheet is closed, or other work waits behind a row on it (agent-ask line keeps such a row on a sheet of its
    # own, plan swift-panda P3), so try the next; any other: the sheet is open and the write failed, so open no second one.
    [ "$rc" = 1 ] || return 1
  done
  aid=$(env -u CLAUDE_CODE_SESSION_ID -u TMUX -u TMUX_PANE -u AGENTCTL_NAME agent-ask post --kind approval --project "$p" ${prof:+--profile "$prof"} \
      --options "$SHEET_OPTS${lo:+|$lo}" --recommend recs --why "each line's recommendation follows the rule that put its row here" \
      --context "$SHEET_CTX - $line" -- "$SHEET_Q start, move to your sheet, or leave each $p agent row below?" </dev/null 2>/dev/null | tail -n 1)
  [[ $aid =~ ^[A-Za-z0-9_-]+$ ]] || return 1
  if ! sheet_gate_all "$prof" "$p" "ask/$aid/$kind" "$gate" "$@"; then
    agent-ask cancel "$aid" "fleet-dispatch could not gate row $* on it" </dev/null >/dev/null 2>&1
    return 1
  fi
  sheet_of[$prof/$p]=$aid
}

# sheet_line_opts <kind> <project> -> the options a line of <kind> adds to its sheet: a project line's two answers,
# "<project> start" and "<project> inbox" (sheet_pick reads both), so an answer naming one is an option agent-ask
# answer takes (ar-10079: offered only in the line's words, a relayed "<project> start" was refused); a row line none.
sheet_line_opts() {
  [ "$1" = project ] || return 0
  printf '%s start=you start the project (its lab stage, its checkout) and dispatch lists its rows|%s inbox=its rows leave the agent board for the project Inbox' "$2" "$2"
}

# sheet_gate_all <profile> <project> <gate> <old gate> <row id>... -- sheet_gate each row; at the first the board will
# not gate, the rows before it lose <gate> again and rc is 1, so a line holds all of its rows or none, and the next
# route joins them again.
sheet_gate_all() {
  local prof=$1 p=$2 g=$3 old=$4 n=0 id
  shift 4
  for id in "$@"; do
    if ! sheet_gate "$prof" "$p" "$id" "$g" "$old"; then
      for id in "${@:1:n}"; do np "$prof" ptask "$p" --owner agent tag --remove "$g" "$id" </dev/null >/dev/null 2>&1; done
      return 1
    fi
    n=$(( n + 1 ))
  done
}

# sheet_gate <profile> <project> <row id> <gate> [old gate] -- tag the agent row <gate>, [old gate] off in the same write.
sheet_gate() {
  local -a rm=()
  [ -z "${5:-}" ] || [ "$5" = "$4" ] || rm=(--remove "$5")
  np "$1" ptask "$2" --owner agent tag --add "$4" "${rm[@]}" "$3" </dev/null >/dev/null 2>&1
}

# route [--dry-run] -- each open agent row with no live owner (row-state) moved to the owner its state names, and each
# open item's unlinked story row linked to it: route_rows over a fresh report. Each pass runs route_rows over its own record (exits_pass).
cmd_route() {
  local dry='' f out rc=0
  case "${1:-}" in '') ;; --dry-run) dry=1 ;; *) say "usage: fleet-dispatch route [--dry-run]"; return 2 ;; esac
  out=$(cmd_row_state --dry-run --json) || rc=$?
  [ "$rc" != 2 ] || { echo "$out"; return 2; }
  f=$(scratch_mktemp) || return 2
  printf '%s\n' "$out" > "$f"
  route_rows "$f" ${dry:+--dry-run}; rc=$?
  rm -f "$f"
  return "$rc"
}

# exits_pass -- the run pass's moves: the pass records each row's owner (row_state_write), which starved reads, and
# route_rows takes each row's move from that record unless promote is held, then inbox_plan_items queues each size L
# or #plan Inbox line its shaping item (route_rows' rc is the pass's). main runs it after the starts, under the pass's lock: no start reads what it moves, and run before them, 38 asks held every start of the 13:31 pass for 17
# minutes (2026-12-06). stage_held is rc 0 while held: `|| return` read it inverted, so route ran only under a promote
# hold and board_unowned_rows climbed from 0 to 171 in a day (2026-12-07, ar-8441).
# The pass's KPI record is read after route (routed_record), so a row the pass moved counts as moved (ar-8999).
exits_pass() {
  pass_mark exits
  if stage_held promote >/dev/null; then row_state_write; return 0; fi
  row_state_write --no-record || return 0
  local rc=0
  route_rows "$ROW_STATE" || rc=$?
  inbox_plan_items
  routed_record
  return "$rc"
}

# route_rows <row-state json file> [--dry-run] -- take the move ROW_STATE_JQ gave each unowned row of the record, and
# each live one's link
# (QUEUE.md, Board contract), so its owner is live on the next record: `shape` promotes the row as a shaping item
# (promote, its slug the row id, tagged `shaping`: the row stays on the board, started, and the item's session splits it into rows S or
# M with a brief, or rewrites it so in place when an open row gates #after/ on it, since a split drops the id that
# gate reads, ar-1380; the tag's return rule is agent-queue cmd_return's, ar-8042), `sheet` puts it on its board's one open decision sheet (sheet_join, recommended as row_state's
# `rec` says: the human sheet with the capability the judge named kept on its line, leave for a kind off or a
# human-merge row with no key, ar-7830), `gate` tags it with the gate its waits skip named, `ungate` takes off
# each #after/ on a row dropped or never filed, so the judge reads the row again, or, where the dropped row's work moved
# to open rows, gates it on those instead, as reap's follow_moved_gates does (moved_copy; plan mighty-dawn P13, ar-7842), and each dead
# #outbox/<slug>, gating it on the open rows filed #from/<slug> (outbox_copy, ar-8441), and each #pr/ on a PR closed
# unmerged, which no merge can clear and no copy carries (ar-8776),
# `link` links an open item's story row to that item (agent-queue link, ar-7563), `settle` runs reap's settle on the
# started rows no live item names, once a run (route_settle, ar-8999), and `project` puts every row a
# project line decides (ROW_STATE_JQ on_line) on one line of its board's sheet (project_join, plan mighty-dawn P14). It posts no
# ask of its own per row: a start-or-drop ask per row held every start of a pass and let the judge of asks drop rows (2026-12-06). A row the board no longer has open on the agent lane is left. At most
# DISPATCH_EXIT_MAX moves a run (0 is no cap), a link not counted (its own `linked N` line), but a project line is never split (exit_capped): the `project` rows of a
# project gather in proj_ids and go on one line once the loop has them all (project_lines). --dry-run prints `<move> TAB <project> TAB <id> TAB <why>` per row and
# moves nothing.
route_rows() {
  local dry='' board rows mv prof p id gate rec item gated why raw g c to end dead_json copy_json out moved=0 linked=0 settle=''
  local -a untag dead_ids
  local -A sheet_of=() copy_of=() proj_ids=() proj_why=() proj_rec=()
  [ "${2:-}" != --dry-run ] || dry=1
  board=$(notes board --json 2>/dev/null) || { say "route: notes board --json failed"; return 1; }
  # raw last: read hands it the rest of the line; no field is empty, since read folds an empty one into its neighbour
  rows=$(route_records "$board" "$1") ||
    { say "route: the row-state record $1 did not parse"; return 1; }
  while IFS=$'\x1f' read -r mv prof p id gate rec item gated why raw; do
    [ -n "$id" ] || continue
    [ "$prof" != - ] || prof=''
    [ "$mv" = link ] || [ "$mv" = settle ] || ! exit_capped "$mv" "${proj_ids[$prof/$p]:-}" "$moved" || continue
    [ -z "$dry" ] || { printf '%s\t%s\t%s\t%s\n' "$mv" "$p" "$id" "$why"; continue; }
    raw=${raw#- \[?\] }; raw=${raw%%<!--*}; raw=${raw%"${raw##*[![:space:]]}"}
    case "$mv" in
      shape)
        PROMOTE_TYPE=check promote "$(jq -cn --arg profile "$prof" --arg project "$p" --arg key "$id" '{profile: $profile, project: $project, owner: "agent", key: $key}')" \
          shaping "$(shape_brief "$p" "$id" "$gated" "$why" "$raw" "$rec")" </dev/null >/dev/null 2>&1 ||
          { say "route: could not start $p $id as a shaping item"; continue; } ;;
      sheet)
        sheet_join "$prof" "$p" "$id" "$rec" "$why; $raw" "$board" ||
          { say "route: $p $id did not join its board's decision sheet"; continue; } ;;
      gate)
        np "$prof" ptask "$p" --owner agent tag --add "$gate" "$id" </dev/null >/dev/null 2>&1 || { say "route: could not gate $p $id #$gate"; continue; } ;;
      ungate)
        untag=() copy_of=() dead_json='' copy_json='' dead_ids=()
        for g in $gate; do [[ $g != after/* ]] || dead_ids+=("${g#after/}"); done
        [ ${#dead_ids[@]} = 0 ] || moved_copies_load "${dead_ids[@]}" || { say "route: could not read where the rows $p $id waits on went"; continue; }
        for g in $gate; do
          case "$g" in
            outbox/*) outbox_copy "${g#outbox/}" "$id" "$prof" ;;
            pr/*) to='' ;;
            *) moved_copy "${g#after/}" "$id" ;;
          esac
          untag+=(--remove "$g")
          for c in $to; do untag+=(--add "after/$c"); done
        done
        np "$prof" ptask "$p" --owner agent tag "${untag[@]}" "$id" </dev/null >/dev/null 2>&1 || { say "route: could not retag $p $id (${untag[*]})"; continue; } ;;
      link)
        out=$(agent-queue link "$item" "$p:$id" ${prof:+"profile=$prof"} --free </dev/null 2>&1) ||
          { say "route: $p agent row $id names queue item $item, which has no row, but would not link ($(tail -n 1 <<<"$out"))"; continue; }
        logline "route: link $p agent row $id to queue item $item"; linked=$(( linked + 1 )); continue ;;
      project)
        [ "${proj_rec[$prof/$p]:-$rec}" != leave ] || rec=leave
        proj_ids[$prof/$p]+=" $id" proj_why[$prof/$p]=$why proj_rec[$prof/$p]=$rec moved=$(( moved + 1 )); continue ;;
      settle) settle+=" $p:$id"; continue ;;
    esac
    logline "route: $mv $p agent row $id ($why)"
    moved=$(( moved + 1 ))
  done <<<"$rows"
  project_lines "$board"
  [ -z "$settle" ] || route_settle "$settle"
  [ -n "$dry" ] || [ "$moved" = 0 ] || say "routed $moved unowned row(s) to their owner"
  [ -n "$dry" ] || [ "$linked" = 0 ] || say "linked $linked story row(s) to their queue item"
  return 0
}

# route_records <board json> <row-state json file> -> route_rows' input, one row a line, fields split by \x1f: move,
# profile, project, id, gate, rec (the line's recommendation, ar-7830), item, gated (an open row gates #after/ on it), why, and the row's raw text,
# for each open agent row of <board json> with no live owner and a move route_rows takes (a started one for settle alone), and each live one carrying a link
# (a live row has no why, so a link's says what it links).
route_records() {
  jq -r --slurpfile b <(printf '%s\n' "$1") '
    ($b[0].rows // [] | map(select(.id != null and .owner == "agent" and (.state == "open" or .state == "doing")))
      | map({key: "\(.project)\t\(.id)", value: .}) | from_entries) as $by
    | ([$b[0].rows[]? | select(.state == "open" or .state == "doing") | (.tags_cased // .tags // [])[] | select(startswith("after/"))
        | {key: .[6:], value: true}] | from_entries) as $gated
    | .rows[]? | select(((.live | not) or .move == "link") and (.move // "" | IN("shape", "sheet", "gate", "ungate", "link", "project", "settle"))) | $by["\(.project)\t\(.key)"] as $row
    | select($row != null and ($row.state == "doing") == (.move == "settle"))
    | [.move, (if ($row.profile // "") == "" then "-" else $row.profile end), .project, .key, (.gate // "-"),
       (.rec // "-"), (.item // "-"), (if $gated[.key] then "1" else "-" end),
       (if .move == "link" and (.why // "") == "" then "the story row of open item \(.item), which has no row" else .why // "" end | gsub("[\t\n\u001f]"; " ")),
       $row.raw] | join("\u001f")' "$2"
}

# outbox_copy <slug> <gated row id> <profile> -> sets to (route_rows' local, read from its board): the open rows of the
# gated row's profile, other than it and any row already gated #after/ on it (no cycle), whose text carries
# #from/<slug>: the rows triage filed from that item's outbox lines (the filed row keeps the line's #from/), which a
# dead #outbox/<slug> gate waits on in its place, as agent-queue outbox-filed rewrites it over one profile's board
# (ar-8441); empty when it filed none.
outbox_copy() {
  to=$(jq -r --arg f "#from/$(tr '[:upper:]' '[:lower:]' <<<"$1")" --arg self "$2" --arg prof "$3" '[.rows[]?
    | select(.id != null and .id != $self and (.state | IN("open", "doing")) and (.profile // "") == $prof
        and ((.tags_cased // .tags // []) | index(["after/\($self)"]) | not)
        and any((.raw // "") | ascii_downcase | splits("\\s+"); . == $f)) | .id] | unique | join(" ")' <<<"$board")
}

# route_settle " <project>:<id> ..." -- route's settle move: the started rows no live item names (ROW_STATE_JQ) go by
# reap's own rules once now, not at the next pass's reap: reap_done_rows un-starts or drops the row of an item that
# ended failed or cancelled, and unstart_orphans closes one whose item landed (land_orphan) or, past
# DISPATCH_REAP_GRACE, closed ok with no PR (orphan_settle), leaving the rest to the orphan timer. Such an item ended
# between the pass's reap and its row-state read, 8 to 25 minutes apart: hc-2033, cancelled 12:35Z, read unowned with
# no move at the 12:45Z pass (2026-12-11, ar-8999). Under the .reap lock, never waiting on it: a reap that holds it
# settles them itself. In a subshell after reap_reset, so nothing the pass's reap cached is read, or kept after; it says
# and logs only the rows a sweep settled.
route_settle() {
  local fd out
  { mkdir -p "$DIR" && exec {fd}>"$DIR/.reap"; } || { say "route: cannot open $DIR/.reap, so the next reap settles the started rows$1"; return 0; }
  if ! flock -n "$fd"; then
    exec {fd}>&-; say "route: a reap holds $DIR/.reap and settles the started rows$1"; return 0
  fi
  out=$(reap_reset; reap_done_rows; unstart_orphans)
  exec {fd}>&-
  [ -n "$out" ] || return 0
  logline "route: settle of the started agent rows no live item names: $(paste -sd ';' <<<"$out")"
  say "route: settled $(grep -c . <<<"$out") started row(s) no live item names"
}

# exit_capped <move> <ids of its project on this run's line> <moves so far> -- rc 0 when DISPATCH_EXIT_MAX stops this
# move (0 is no cap; a link, one queue write, is never capped or counted); a project with a row on this run's line takes the rest of its rows past it: one project, one line.
exit_capped() {
  [ "$1" != project ] || [ -z "$2" ] || return 1
  [ "$DISPATCH_EXIT_MAX" != 0 ] && [ "$3" -ge "$DISPATCH_EXIT_MAX" ]
}

# shape_brief <project> <row id> <gated: 1 or -> <why> <row text> [rec] -> the task of a row's shaping item (route_rows): the
# session splits the row into agent rows each S or M with a brief, or, for one piece of work or a row an open row gates
# #after/ on (a split drops the id that gate reads, ar-1380), rewrites it in place and returns the item so dispatch picks it.
# An ungated `duplicate` skip instead checks the work the judge named and drops the row onto it (agent-queue drop) when
# it covers the whole change (ar-8733). The item is filed as check (route_rows), not the row's own type: it ends in
# board rows, never a PR, and check's kinds.json exit is report, not pr, so a close reads unrated, not no-pr (OUTCOME_JQ; ar-8837).
shape_brief() {
  local how="Split it into agent rows each #size/s or #size/m with a brief (notes ptask $1 --owner agent split $2 --as ...), or, when it is one piece of work, rewrite the row in place to S or M with a brief."
  [ "$3" != 1 ] || how="An open row gates #after/ on $2, so keep its id: rewrite the row in place to S or M with a brief, and file any work beyond that as new rows."
  [ "$3" = 1 ] || [[ "$4" != "judge: duplicate:"* ]] ||
    how="Check the queue item or PR the reason names. When it covers the whole change: agent-queue drop $2 --dup-of <its slug> (an open item) or --done-by <owner/repo#N> (a merged PR) --why \"<what covers it>\", and stop. When it covers part: rewrite the row in place to what is left, S or M with a brief. When it covers none: rewrite the row so its difference from that work is plain."
  # rec ask: the judge's human step is a decision (skip_move), a choice the human answers by an ask, never a sheet line.
  [ "${6:-}" != ask ] ||
    how="Its human step is a decision, which is an ask (capabilities.md), never a sheet line. When the row, its links or a check you can run already settle it, rewrite the row in place to the agent work that is left. Else post that decision as one ask in plain words with your pick (agent-ask post --recommend), gate the row on it (notes ptask $1 --owner agent tag --add ask/<its id> $2), and rewrite the row in place so the work after the answer is agent work, S or M with a brief."
  printf 'Shape agent row %s of %s, which no worker can take as it reads (%s). %s Change no code. A row kept in place: agent-queue return %s --why "shaped in place", so dispatch picks it; a split: agent-queue move %s done --status ok. Row: %s\n' \
    "$2" "$1" "$4" "$how" "$2" "$2" "$5"
}

# suggest [--json] -- the Candidates list: every open agent-lane row (and every row a worker takes)
# of each project from dev up with a repo, in each DISPATCH_PROFILES profile (the list `run` reads), in RANK_JQ order. Each
# carries `why`; `auto`, whether a worker in workers.json takes it (widening one is a line there);
# `verdict`, the latest under this policy for this text, or `unjudged`; `held`, whether an active
# queue item holds its area (ROW_JQ area_held, as picks and t3_picks read it); and `blocked`, every counted reason it would not start (nobody_why,
# a gate not yet clear (gate_wait), size, the judge's skip, a held area; a row whose gates cleared
# reads neither size nor skip, as picks does not), with `active` on a row no worker takes when its repo moved
# in the last day. Display only: it never judges, claims or queues. `--write` stores it for the hub
# Candidates fold (candidates_write); each real `run` does that.
cmd_suggest() {
  local cands
  load_gates; load_pool_idle
  cands=$(SUGGEST=1 VERDICTS=/dev/null cmd_candidates)
  [ -n "$cands" ] || { [ "${1:-}" = --json ] || echo "suggest: no open agent row"; return 0; }
  # bounded: project area names, one per project; one line per dispatch policy rule
  jq -sc --slurpfile triage_queued <(triage_queued_json "$cands") --arg sig "$(policy_sig)" --argjson games "$(game_areas <<<"$cands")" --argjson prules "$(policy_rules)" --slurpfile v <(latest_verdicts) \
    --argjson busy "$(busy_areas)" "$RANK_JQ$ROW_JQ"'
    ($v | map({key: ([.project, .owner, .key] | tostring), value: .}) | from_entries) as $by
    | map(. as $c | $by[[.project, .owner, .key] | tostring] as $d
      | . + {auto: (.worker != ""), area: row_area($d; $games), stale: ($d != null and $d.verdict != "failed" and $d.policy != $sig),
             verdict: (if $d == null then "unjudged" elif $d.verdict == "failed" then "failed"
                       elif ($d | usable($prules) | not) or ($d | holds($c) | not) then "unjudged"
                       elif ($d | red_unclear($c)) then "dispatch" else $d.verdict end)}
      | . + {held: area_held($busy),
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

# candidates_end_write -- the pass's tail write of the candidates snapshot (main). cmd_run wrote it right after its probe,
# ahead of its asks, starts and judge: written only at the tail, a pass the unit killed at its RuntimeMaxSec or stalled in
# a judge call wrote none, and the bar hid the candidates rows past SNAPSHOT_STALE_SECS (2026-12-10, ar-8872). The tail
# reads the boards again (26 s on 170 rows, 2026-12-10) only when the early write did not land (no snapshot, or one older
# than this pass: SECONDS is its age) or the judge wrote verdicts since (the verdicts file is newer). A start leaves the
# snapshot as it is, as candidates_drop took its row out; what the post-pass steps change shows from the next pass.
candidates_end_write() {
  local now; now=$(date +%s)
  [ ! -e "$CANDIDATES" ] || [ "$VERDICTS" -nt "$CANDIDATES" ] || (( now - $(stat -c %Y "$CANDIDATES") > SECONDS )) || return 0
  candidates_write
}

# latest verdict per row, as JSON lines, of those in force (in_force): a row its failures hold reads
# `failed`, and one whose failure expired its verdicts reads none until it is judged again. An
# `error` record does not replace an earlier verdict: a call that failed or named no rule says
# nothing about the row, so its stale-but-usable verdict stays and the row is judged again
# (judged_keys skips errors); with no other, the error shows.
latest_verdicts() {
  [ -f "$VERDICTS" ] || return 0
  # bounded: a numeric setting
  jq -cRn --argjson tries "$DISPATCH_FIX_TRIES" --arg cut "$(skip_cut)" "$IN_FORCE_JQ"'[inputs | fromjson? | objects] | group_by([.project, .owner, .key])[]
    | in_force($tries; $cut) | ((map(select(.verdict != "error")) | last) // last) | values' "$VERDICTS" 2>/dev/null
}

# pr_rule_verdict <rule> <project> <lane> <key> -- rc 0 when the row's latest verdict is a dispatch under one of
# policy.md's PR-only rules (legal-pr, auth-pr), or its earlier item (a restart after a `failed` verdict finds none in
# force) carries the rule as a tag. promote tags its item with the rule, item_brief runs that PR-only and parks the PR
# for the human: legal-pr a privacy or terms draft whose text the human approves (ask VrW5JU, ar-7194), auth-pr an
# auth row of the human-merge list (authpr_row, hc-2205).
pr_rule_verdict() {
  agent-queue show "$4" --json 2>/dev/null | jq -e --arg r " $1 " '(" " + (.tags // "") + " ") | contains($r)' >/dev/null 2>&1 ||
    latest_verdicts | jq -e --arg r "$1" --arg p "$2" --arg l "$3" --arg k "$4" \
      'select(.project == $p and .owner == $l and .key == $k and .verdict == "dispatch" and .rule == $r)' >/dev/null
}

# pr_rule_tags <project> <lane> <key> <tags> -> the tags plus each PR-only rule (legal-pr, auth-pr) the row's
# verdict names (pr_rule_verdict), each once: promote's tags for the item.
pr_rule_tags() {
  local r t="$4"
  for r in legal-pr auth-pr; do ! pr_rule_verdict "$r" "$1" "$2" "$3" || [[ " $t " == *" $r "* ]] || t="${t:+$t }$r"; done
  printf '%s' "$t"
}

# auth_words_only <text> -- rc 0 when the text names a DISPATCH_T3_SKIP_WORDS word and every one it names is an auth word
# (DISPATCH_T3_AUTHPR): login or access-control work, with no secret, key, prod, money or release word beside it.
auth_words_only() {
  local m n=0
  [ -n "${DISPATCH_T3_AUTHPR:-}" ] && [ -n "${DISPATCH_T3_SKIP_WORDS:-}" ] || return 1
  while IFS= read -r m; do
    [ -n "$m" ] || continue
    re_icase "$m" "$DISPATCH_T3_AUTHPR" || return 1
    n=$((n + 1))
  done < <(grep -oiE -- "$DISPATCH_T3_SKIP_WORDS" <<<"$1")
  [ "$n" -gt 0 ]
}

# authpr_row <project> <key> <text> [judging] -- rc 0 when a row the human-merge list holds may still pass the tier-3
# gate under policy.md's auth-pr rule: its text names auth words alone (auth_words_only) and its latest verdict is
# an auth-pr dispatch (pr_rule_verdict). judging (unjudged_rows) passes any such row, so the judge can name the rule
# at all; a verdict already in force for its text is held there, and every other walk (fill, trainee) needs the
# auth-pr verdict, so a `fits` dispatch or no verdict never starts one (hc-2205).
authpr_row() {
  auth_words_only "$3" || return 1
  [ -z "${4:-}" ] || return 0
  pr_rule_verdict auth-pr "$1" agent "$2"
}

# judge_failed -- the words a pass whose judge failed carries, with the judge's own reason.
judge_failed() { printf 'could not judge the new rows%s' "${JUDGE_WHY:+ ($JUDGE_WHY)}"; }

cmd_report() {
  latest_verdicts | jq -r --arg sig "$(policy_sig)" '[.verdict, .size // "-", (.tier // "-" | tostring),
      .project, .owner, .area // "-", .key, (.reason // "") + (if .verdict != "failed" and .policy != $sig then " (stale: policy changed)" else "" end)] | @tsv' |
    sort | awk -F'\t' '{ printf "%-9s %-2s t%-2s %-16s %-6s %-12s %s\n           %s\n", $1, $2, $3, $4, $5, $6, substr($7, 1, 90), $8 }'
}

# cmd_verdicts -- latest_verdicts, each with plan: true when it is a skip by one of
# DISPATCH_PLAN_RULES (a row row-state shapes); fleet-bench's next_up_blocked reads it
cmd_verdicts() {
  latest_verdicts | jq -c --arg rules "$DISPATCH_PLAN_RULES" \
    '($rules | split(" ") | map(select(. != ""))) as $r | . + {plan: (.verdict == "skip" and ((.rule // "") | IN($r[])))}'
}
