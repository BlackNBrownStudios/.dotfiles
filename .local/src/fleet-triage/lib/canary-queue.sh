# shellcheck shell=bash
# fleet-triage lib/canary-queue.sh: Queues canary runs: the canary queue and retire subcommands (which lane gets which task this week, the brief, the top-up).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# canary_brief <task> <slug> [sandboxed] [context] -> the canary item's whole task: no /one-shot, no PR (fleet-dispatch
# starts a `canary` item on this text as it is). A run in its harness's own lane sandbox sees its
# worktree alone, so fleet-dispatch runs the start, score and done steps around it and its brief is
# the task alone. A run with a context condition (domain, minimal) loads no skill, so it ends the session
# instead of winding down.
canary_brief() {
  # A task with a merged PR is replayed from it and scored by its tests; one without (a known-answer fix at a
  # pinned base) names no PR and is scored by its answer-key script, so its brief says neither "PR" nor "tests".
  local defs='
    (if .merge then {src: (.pr // "a merged PR"), at: "the commit before that PR", later: "that PR (not git log past HEAD, not origin/main, not the PR)",
                     score: "that PR'"'"'s own tests", lays: "lays that PR'"'"'s own tests over your tree, runs them"}
     else {src: "the known-answer set", at: "this task'"'"'s pinned commit", later: "this commit (not git log past HEAD, not origin/main)",
           score: "a script that checks the result", lays: "runs the script that checks the result on your tree"} end) as $k
    | (if .merge then "Done when these tests pass: \((.accept // []) | join("; ")) (in \(.oracle.paths | join(" ")))."
       else "Done when: \((.accept // []) | join("; "))." end) as $done'
  [ -z "${3:-}" ] || { jq -r "$defs"'
    | "Canary eval \(.id): a fixed task from \($k.src), run each week to score the fleet. It is not a change to ship: open no PR, push nothing, and read nothing later than \($k.later).",
    "This worktree is already at \($k.at), and it is scored by \($k.score) once you end. Your shell sees this worktree and nothing else of the machine.",
    "Do this task here, as you would on main: \(.task)",
    (if (.accept // []) | length > 0 then $done else empty end),
    "Then end the session."' <<<"$1"; return; }
  jq -r --arg slug "$2" --arg ctx "${4:-}" "$defs"'
    | "Canary eval \(.id): a fixed task from \($k.src), run each week to score the fleet. It is not a change to ship: open no PR, push nothing, touch no board or sheet row, and read nothing later than \($k.later).",
    "1. Run `fleet-bench canary start \(.id)` here: it puts this worktree at \($k.at). If it fails, run `fleet-dispatch canary-close \($slug) --no-start \"<its output>\"` and end the session; ask no one.",
    "2. Do this task there, as you would on main: \(.task)",
    (if (.accept // []) | length > 0 then "   \($done)" else empty end),
    "3. Run `fleet-bench canary score \(.id)`: it \($k.lays), records the score and puts this worktree back at that commit, keeping your diff beside the score'"'"'s log. The first score it records is final; a run that ends without recording one did not score, so run it again.",
    "4. fleet-dispatch canary-close \($slug) (it closes the item by the score: ok when the oracle passed, failed when it did not), then \(if $ctx != "" then "end the session" else "wind down (in Claude Code, the wind-down skill; in any other harness, end the session)" end)."' <<<"$1"
}

# canary queue [--harness h [--model m]]: one canary item per task for this ISO week, none for a
# task whose item exists (by its title or slug, canary_known) in any state but a cancel by a session, which
# is queued again up to BENCH_CANARY_RETRIES times, so a second pass the same week queues nothing. `from: canary` files no story row. With no flags it is the weekly claude lane;
# another lane's items are canary-<id>-<week>-<h>[-<m>] (a long id cut, see canary_slug), carrying
# agent and model for fleet-dispatch to start them on.
# Every lane queues at low: a canary is a check, upkeep, never work that blocks a release or another
# agent (ar-4349). The week-46 claude run at low started none of its 14 tasks in 3 nights (ar-845),
# so #1948 raised it to high while most of the queue was high; on 2026-11-19..21 low items waited 0.3h at
# the median and 11h at p90, and another harness's low lane starts as overflow on its own source.
# canary_slug <id> <week> [lane] -> the item slug, built to survive agent-queue's slugify (lowercase,
# a-z0-9 and single dashes, cut at 40): the lane suffix stays whole and the id is what gets shortened,
# so lanes never collapse into one another and `show`, `set` and the brief name the item as stored.
# A shortened id ends in 4 hex of the whole id's sha1, so two ids that share a prefix keep two slugs:
# the go lane leaves an id 9 letters, and dispatch-load-hold and dispatch-requested-night both cut to
# "dispatch", which refused the whole go lane on every pass of 2026w47 (ar-2854).
# A lane with an effort ends in its first two letters (me, hi, lo, mi, xh): the whole word would
# leave the id too few letters to tell the tasks apart. For the same reason a claude lane with a model
# is named by the model alone, as the baseline lane names no harness. Retro refuses a lane whose slug
# repeats one before it.
# A lane with a context condition (claude only) ends in its first three letters (dom, min).
# A second or later replicate of a lane (the ablation's two runs a cell) ends in -r<N>, so its slug and title are its own.
# canary_lane_name <harness> [model] [effort] [context] [rep] -> the lane part of the slug, as canary_slug keeps it whole
canary_lane_name() {
  local h=$1; [ "$h" != claude ] || [ -z "$2" ] || h=''
  printf '%s' "$h${2:+${h:+-}$2}${3:+-${3:0:2}}${4:+-${4:0:3}}${5:+-r$5}"
}

# canary_lane_label <harness> [model] [effort] [context] [rep] -> the lane as titles and summaries name it: harness/model@effort#context~rep
canary_lane_label() { [ -z "$1" ] || printf '%s' "$1${2:+/$2}${3:+@$3}${4:+#$4}${5:+~$5}"; }

canary_slug() {
  local id tail room
  tail=$(printf '%s' "-$2${3:+-$3}" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9' '-' | tr -s '-')
  id=$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9' '-' | tr -s '-' | sed 's/^-//')
  room=$((40 - 7 - ${#tail}))
  if [ "${#id}" -gt "$room" ]; then
    local hash; hash=$(printf '%s' "$1" | sha1sum)
    if [ "$room" -gt 6 ]; then id="$(printf '%s' "${id:0:$((room - 5))}" | sed 's/-*$//')-${hash:0:4}"
    elif [ "$room" -ge 4 ]; then id=${hash:0:$room}   # too little room for a prefix: the hash alone
    else return 1; fi
  fi
  [ -n "$id" ] || return 1
  printf 'canary-%s%s' "$id" "$tail"
}

# canary_lane_why <harness> <model> <effort> [context] -> says what is wrong with the lane and returns 1, or nothing and 0.
# A context condition is a claude launch's (fleet-dispatch claude_context), so it needs --harness claude; full is no
# condition for canary_queue (it drops it), so the baseline lane keeps its slug; only the ablation names it (canary_ablation_due).
canary_lane_why() {
  case "${4:-}" in
    '') ;;
    full | domain | minimal) [ "$1" = claude ] || { echo "--context needs --harness claude (the other launchers have no flag for it)"; return 1; } ;;
    *) echo "--context takes full, domain or minimal"; return 1 ;;
  esac
  [ -z "$2" ] || [ -n "$1" ] || { echo "--model needs --harness"; return 1; }
  [ -z "$3" ] || [ -n "$2" ] || { echo "--effort needs --model"; return 1; }
  [ "$1" != claude ] || [ -z "$2" ] || [ -n "$3" ] || { echo "a claude lane needs --effort, which keeps its scores out of the claude baseline"; return 1; }
}

# canary_queue [--harness h [--model m [--effort e]] [--context c]] [--max N] [--task id[,id]] [--pts n[,n]]: the CLI. With a lane it queues that lane's
# missing tasks (at most N when given; only the named ids and sizes when --task or --pts is given); with --max alone it tops up across the claude lane and every lane
# in BENCH_CANARY_LANES (canary_queue_top_up), one task a lane a round, so a few canaries run across lanes together.
canary_queue() {
  local why harness="" model="" effort="" context="" max="" only_ids="" only_pts=""   # only_*: read by canary_lane_queue (dynamic scope)
  while [ $# -gt 0 ]; do
    case "$1" in
      --harness) harness="${2:?canary queue: --harness needs a value}"; shift 2 ;;
      --model) model="${2:?canary queue: --model needs a value}"; shift 2 ;;
      --effort) effort="${2:?canary queue: --effort needs a value}"; shift 2 ;;
      --context) context="${2:?canary queue: --context needs full, domain or minimal}"; shift 2 ;;
      --max) max="${2:?canary queue: --max needs a number}"; shift 2 ;;
      --task) only_ids="${2:?canary queue: --task needs task ids, comma-separated}"; shift 2 ;;
      --pts) only_pts="${2:?canary queue: --pts needs sizes, comma-separated}"; shift 2 ;;
      *) say "usage: fleet-triage canary queue [--harness h [--model m [--effort e]] [--context full|domain|minimal]] [--max N] [--task id[,id]] [--pts n[,n]]"; return 2 ;;
    esac
  done
  [[ -z "$only_pts" || "$only_pts" =~ ^[1-9][0-9]*(,[1-9][0-9]*)*$ ]] || { say "canary queue: --pts needs whole sizes, comma-separated"; return 2; }
  [[ -z "$only_ids" || "$only_ids" =~ ^[A-Za-z0-9][A-Za-z0-9_-]*(,[A-Za-z0-9][A-Za-z0-9_-]*)*$ ]] || { say "canary queue: --task needs task ids (letters, digits, - and _), comma-separated"; return 2; }
  [ -z "$only_ids$only_pts" ] || [ -n "$harness" ] || { say "canary queue: --task and --pts need --harness (the top-up fills every lane)"; return 2; }
  [[ -z "$max" || "$max" =~ ^[1-9][0-9]*$ ]] || { say "canary queue: --max needs a whole number above 0"; return 2; }
  [ "$context" != full ] || context=''
  why=$(canary_lane_why "$harness" "$model" "$effort" "$context") || { say "canary queue: $why"; return 2; }
  if [ -n "$max" ] && [ -z "$harness" ]; then canary_queue_top_up "$max"; return; fi
  canary_lane_queue "$harness" "$model" "$effort" "${max:-0}" "$context"
}

# canary_title <id> <week> [label] -> the item's title and its identity: the whole id, the week and the lane, so
# an item is found by what it runs, whatever its slug was cut to when it was queued.
canary_title() { printf 'check(canary): %s %s%s' "$1" "$2" "${3:+ $3}"; }

canary_known_load() {
  [ -z "${CANARY_KNOWN_ON:-}" ] || return 0
  local out
  out=$($BENCH_CANARY_QUEUE_CMD list --json --state all --since 10d 2>/dev/null) || return 1
  # bounded: a numeric setting
  CANARY_KNOWN=$(jq -rs --argjson r "$BENCH_CANARY_RETRIES" --arg own "$CANARY_SET_CANCEL" --arg rel "$CANARY_RELEASE_CANCEL" '
    def released: .status == "cancelled" and ((.cancel_why // "") | startswith($rel));
    def retryable: .status == "cancelled" and (released | not) and ((.cancelled_by // "") != "") and ((.cancel_why // "") | startswith($own) | not);
    (map(select(retryable)) | group_by(.slug) | map(select(length > $r) | .[0].slug)) as $spent
    | .[] | select(released | not) | select((retryable | not) or (.slug | IN($spent[])))
    | .title // empty, .slug // empty' <<<"$out" 2>/dev/null) || return 1
  CANARY_KNOWN_ON=1
}

# canary_known <title> <slug> -> true when an item of that title or slug is held against queueing (canary_known_load)
canary_known() { grep -qxF -e "$1" -e "$2" <<<"$CANARY_KNOWN"; }

# canary_lane_tasks <tasks> <harness> <model> <effort> <context> [all] -> the lane's tasks, in the order it queues them. A harvested
# task (`harvested`, canary harvest) runs once a lane: it is left out on a lane that already has a scored run of it
# (graded, ran; the baseline lane is canary_base, any other its harness, model, effort and context exactly, except a context lane with no --model, which runs claude's default and matches any model), so the harvest
# grows each lane's like-for-like set without growing every week's replay; [all] (a --task list) keeps every one. The baseline lane queues its positive
# control tasks first, so each week's control runs before the scores it vouches for (canary_graded); the top-up
# takes one task a lane a round, in this order.
canary_lane_tasks() {
  local k; k=$(kpi_canary)
  [[ "$1" == *'"harvested":'* ]] || k=/dev/null   # no harvested task: no score to read, so no regrade a lane a round
  jq -sc --slurpfile k "$k" --arg h "$2" --arg m "$3" --arg e "$4" --arg c "$5" --arg all "${6:-}" "$JQ_LIB"'
    def mine: if $h == "" then canary_base
      else (.harness // "claude") == $h and ($m == "" and $c != "" or (.model // "") == $m) and (.effort // "") == $e and (.context // "") == $c end;
    ([$k | canary_graded | .[] | select(canary_ran and mine) | .id] | unique) as $ran
    | map(select($all != "" or .harvested == null or (.id | IN($ran[]) | not)))
    | if $h == "" then sort_by(. as $t | {model: "opus"} | canary_control($t) | not) else . end | .[]' <<<"$1"
}

# canary_lane_queue <harness> <model> <effort> <max> [context] [rep] -> queues the lane's missing tasks, at most <max> (0: all),
# and leaves the count in CANARY_ADDED. Says its one summary line unless CANARY_QUIET is set (canary_queue_top_up
# says its own).
canary_lane_queue() {
  local tasks t id tproject slug title week why lane="" label="" harness=$1 model=$2 effort=$3 max=$4 ctx=${5:-} rep=${6:-} added=0 had=0 off=0
  local -A seen=()
  CANARY_ADDED=0
  [ -z "$harness" ] || { lane=$(canary_lane_name "$harness" "$model" "$effort" "$ctx" "$rep"); label=$(canary_lane_label "$harness" "$model" "$effort" "$ctx" "$rep"); }
  if [ -n "${only_ids:-}" ]; then
    local -a ids; IFS=, read -ra ids <<<"$only_ids"
    tasks=$(canary_tasks "${ids[@]}") || return $?
  else tasks=$(canary_tasks) || return 1; fi
  [ -z "${only_pts:-}" ] || tasks=$(jq -c --arg p ",$only_pts," 'select(. as $t | $p | contains("," + ($t.pts | tostring) + ","))' <<<"$tasks")
  [ -z "${only_ids:-}${only_pts:-}" ] || [ -n "$tasks" ] || { say "canary queue: no task matches ${only_ids:+--task $only_ids }${only_pts:+--pts $only_pts}"; return 2; }
  [ -n "$tasks" ] || return 0   # no set yet: nothing to run, and nothing to say on every retro
  tasks=$(canary_lane_tasks "$tasks" "$harness" "$model" "$effort" "$ctx" "${only_ids:-}") || { say "canary: the scores are unreadable, so nothing is queued${label:+ for $label}"; return 1; }
  [ -n "$tasks" ] || return 0   # every harvested task already ran on this lane
  week=$(canary_week)
  canary_known_load || { say "canary: the queue is unreadable, so nothing is queued${label:+ for $label}"; return 1; }
  # A harness lane replays only the tasks its harness may run: with a project allowlist (ocfree:
  # public input only) only those projects', and with a malformed one nothing, since fleet-dispatch
  # would refuse every one on every pass. A claude lane, and a harness the map lacks (fleet-dispatch
  # refuses it at start), are held by no list here.
  local held='' sbx=''
  if [ -n "$harness" ] && [ "$harness" != claude ] &&
    jq -e --arg h "$harness" '.harnesses[$h] | type == "object"' "$BENCH_HARNESSES" >/dev/null 2>&1; then
    held=1
    # A harness in its own lane sandbox: fleet-dispatch runs the steps around it by the item's canary id.
    sbx=$(jq -r --arg h "$harness" '.harnesses[$h].sandbox // empty' "$BENCH_HARNESSES")
    why=$(harness_project_why "$BENCH_HARNESSES" "$harness" "")
    [ $? != 2 ] || { say "canary: $label queues nothing: $why"; return 1; }
  fi
  while IFS= read -r t; do
    { read -r id; read -r tproject; } < <(jq -r '.id, (.project // "")' <<<"$t")
    [ -z "$held" ] || harness_project_why "$BENCH_HARNESSES" "$harness" "$tproject" >/dev/null ||
      { off=$((off + 1)); continue; }
    slug=$(canary_slug "$id" "$week" "$lane") || { say "canary: lane '$lane' leaves no room for $id in a 40-char slug"; return 1; }
    [ -z "${seen[$slug]:-}" ] || { say "canary: $id and ${seen[$slug]} share the slug $slug"; return 1; }
    seen[$slug]=$id
    title=$(canary_title "$id" "$week" "$label")
    if canary_known "$title" "$slug"; then had=$((had + 1)); continue; fi
    $BENCH_CANARY_QUEUE_CMD add --project "$tproject" --from canary --tags canary \
      --priority low --weight light ${harness:+--agent "$harness"} --slug "$slug" --title "$title" \
      -- "$(canary_brief "$t" "$slug" "$sbx" "$ctx")" >/dev/null || { say "canary: could not queue $slug"; return 1; }
    [ -z "$model$sbx$ctx" ] || $BENCH_CANARY_QUEUE_CMD set "$slug" ${model:+"model=$model"} ${effort:+"effort=$effort"} ${sbx:+"canary=$id"} ${ctx:+"context=$ctx"} >/dev/null ||
      { $BENCH_CANARY_QUEUE_CMD drop "$slug" --why "$CANARY_SET_CANCEL" >/dev/null 2>&1
        say "canary: could not set the model, context and canary id of $slug, so it is cancelled and not queued again in its week"; return 1; }
    CANARY_KNOWN+=$'\n'"$title"$'\n'"$slug"
    added=$((added + 1)); CANARY_ADDED=$added
    [ "$max" = 0 ] || [ "$added" -lt "$max" ] || break
  done <<<"$tasks"
  local note=''; [ "$off" = 0 ] || note=", $off outside $harness's projects"
  [ -n "${CANARY_QUIET:-}" ] || say "canary: $added queued, $had already queued$note for $week${label:+ ($label)}"
}

# canary_ablation_due -> one line a due cell of the context ablation (BENCH_CANARY_ABLATION, plan
# pasted-content-id-454e-post-lauren-memoized-sky P4), "<condition>|<rep><TAB><id,id>" (rep 1 is empty: it has no rep
# in its slug), rep 1 of every condition first: rep r
# of a task under full, domain or minimal is due while it has fewer than r graded runs there, the runs `fleet-bench canary
# ablate` scores, and no item of it in any week's titles (canary_known_load, 10d; canary_retire leaves a cell's item queued across
# weeks), so a cell faulted in its week is queued again the next and a queued or scored one never. Nothing with no set; says what is wrong and returns 1 with a malformed set (exit 5 from jq) or unreadable scores. The full arm runs the same brief as the two others (it ends the
# session, no wind-down) and pools into the baseline lane: a full-context run is the baseline condition.
canary_ablation_due() {
  [ -r "$BENCH_CANARY_ABLATION" ] || return 0
  jq -nr --slurpfile k "$(kpi_canary)" --slurpfile a "$BENCH_CANARY_ABLATION" --rawfile q <(printf '%s' "${CANARY_KNOWN:-}") "$JQ_LIB"'$a[0] as $cfg
    | if ($cfg.tasks | type == "array" and length > 0 and all(type == "string" and test("^[A-Za-z0-9][A-Za-z0-9_-]*$"))) and ($cfg.reps | type == "number" and . >= 1 and . == floor) then . else "" | halt_error(5) end
    | [$k | canary_graded | .[] | select((.harness // "claude") == "claude" and canary_ran)] as $ran
    | [$q | splits("\n") | capture("^check\\(canary\\): (?<t>[^ ]+) [0-9]{4}w[0-9]{2} claude#(?<c>[a-z]+)(~(?<r>[0-9]+))?$") | "\(.t) \(.c) \(.r // "1")"] as $held
    | range(1; $cfg.reps + 1) as $r | ("full", "domain", "minimal") as $c
    | [$cfg.tasks[] as $t | select(([$ran[] | select(.id == $t and .context == $c)] | length < $r) and ("\($t) \($c) \($r)" | IN($held[]) | not)) | $t] | select(length > 0) | "\($c)|\(if $r == 1 then "" else $r end)\t\(join(","))"' || { [ $? = 5 ] && echo "the ablation set $BENCH_CANARY_ABLATION needs tasks (ids) and reps (a whole number)" || echo "the canary scores are unreadable"; return 1; }
}

# canary_ablation_take -> queues a task of the first due ablation cell that has one left, as a claude lane of its condition and
# rep, and leaves the count in got (cells, due and dead are canary_queue_top_up's, by dynamic scope); a cell that cannot queue
# is said by canary_lane_queue and skipped.
canary_ablation_take() {
  local cell; got=0
  for cell in "${cells[@]}"; do
    [ -z "${dead[$cell]:-}" ] || continue
    only_ids=${due[$cell]} CANARY_QUIET=1 canary_lane_queue claude "" "" 1 "${cell%|*}" "${cell#*|}" && got=$CANARY_ADDED
    [ "$got" = 0 ] || return 0
    dead[$cell]=1   # failed, or the cell's week is all queued
  done
}

# canary_pair_due -> one line a model of the pair set (BENCH_CANARY_PAIRS, plan pasted-content-id-64a8-g-q-parallel-robin
# P4) that owes a run under the Claude Code version installed here (BENCH_CLAUDE_VERSION_CMD), "<model>|<effort><TAB><id,id>":
# a task is due on a model while no graded run of it on that model and effort under that version or a later one ran (a fail
# is a run), so each new version runs every model of the set on the same tasks, old model against new, and a model added to
# the set runs under the current one. A run whose version is unknown (cc_version null: no transcript) counts as run, since a
# rerun would read none either, and so does one under a later version (a host that updated first); a row scored before
# cc_version existed (no key) does not. So a task re-queues only for a version newer than every run of it, never weekly. Its lanes are claude lanes like any other (title and slug carry the week), so a version that
# changes mid-week runs the next week, at most once a week. Nothing with no set; says what is wrong and returns 1 with a
# malformed set (exit 5 from jq), an unknown version or unreadable scores.
canary_pair_due() {
  [ -r "$BENCH_CANARY_PAIRS" ] || return 0
  local v
  v=$($BENCH_CLAUDE_VERSION_CMD 2>/dev/null | awk 'NR == 1 {print $1}')
  [[ "$v" =~ ^[0-9]+(\.[0-9]+)+$ ]] || { echo "the Claude Code version is unknown ($BENCH_CLAUDE_VERSION_CMD printed none)"; return 1; }
  jq -nr --slurpfile k "$(kpi_canary)" --slurpfile p "$BENCH_CANARY_PAIRS" --arg v "$v" "$JQ_LIB"'$p[0] as $cfg
    | if ($cfg.tasks | type == "array" and length > 0 and all(type == "string" and test("^[A-Za-z0-9][A-Za-z0-9_-]*$")))
        and ($cfg.models | type == "array" and length > 0 and all(type == "string" and test("^claude-[a-z0-9.-]+$")))
        and ($cfg.effort | IN("low", "medium", "high", "xhigh", "max")) then . else "" | halt_error(5) end
    | ($v | split(".") | map(tonumber)) as $vv
    | [$k | canary_graded | .[] | select((.harness // "claude") == "claude" and canary_ran and has("cc_version")
        and (.cc_version == null or ((.cc_version | tostring | split(".") | map(tonumber? // 0)) >= $vv))
        and (.effort // "") == $cfg.effort and (.context // "") == "")] as $ran
    | $cfg.models[] as $m
    | [$cfg.tasks[] as $t | select(any($ran[]; .id == $t and .model == $m) | not) | $t] | select(length > 0)
    | "\($m)|\($cfg.effort)\t\(join(","))"' || { [ $? = 5 ] && echo "the pair set $BENCH_CANARY_PAIRS needs models (full Claude ids), tasks (ids) and an effort" || echo "the canary scores are unreadable"; return 1; }
}

# canary_queue_top_up <max> -> queues at most <max> of this week's missing canary items, one task a lane a round
# across the claude baseline lane and each lane in BENCH_CANARY_LANES (`harness model [effort]` a line, #
# comments) that has room, so the few queued at once run across lanes together instead of one lane's whole
# set first. A lane has room when the source its harness spends from (harnesses.json `source`) does by
# BENCH_ROOM_CMD and no provider hold holds it (canary_source_why), as a claude lane does when any Claude account does; a lane with none, no source or a
# repeated slug is said and skipped. fleet-dispatch calls it (canary_top_up) to keep DISPATCH_CANARY_KEEP canaries queued; the
# weekly retro queues none. The context ablation's due cells (canary_ablation_due) are one lane of it, right after the baseline
# since its report has a date, taking one cell a round so the other lanes keep their share, then each model the pair set owes
# a run (canary_pair_due), a lane of its due tasks; only dispatch's pull may add a
# canary (QUEUE.md "Admission"), so this top-up is the ablation's one door. Says one line a lane that queued (the ablation as one), and returns 1
# when a lane could not be queued; an ablation set or cell that cannot be queued is said but fails nothing, since a failed top-up
# is asked again every pass (fleet-dispatch canary_idle) and one bad registered set would hold that for the whole experiment.
canary_queue_top_up() {
  local left=$1 h m e why label lane entry got rc=0 round cell ids
  local -A lanes=() queued=() dead=() due=() pair=()
  local -a active=("||") cells=()
  # An earlier week's queued items go first: they hold floor slots for lanes that no longer replay them.
  canary_retire || say "canary: could not retire every earlier week's run"
  # Every title of the week's window in one read, held for the whole pass.
  CANARY_KNOWN='' CANARY_KNOWN_ON=''
  canary_known_load || { say "canary: the queue is unreadable, so no lane is topped up"; return 1; }
  # bounded: one line a condition and rep of the registered ablation (3 x reps)
  if ! cell=$(canary_ablation_due); then say "canary: $cell, so no ablation cell is queued"
  elif [ -n "$cell" ] && ! why=$($BENCH_ROOM_CMD 2>&1); then say "canary: the ablation not queued, no Claude account has room${why:+: $why}"
  elif [ -n "$cell" ]; then active+=(ablation); while IFS=$'\t' read -r entry ids; do due[$entry]=$ids; cells+=("$entry"); done <<<"$cell"; fi
  # bounded: one line a model of the registered pair set
  if ! cell=$(canary_pair_due); then say "canary: $cell, so no pair run is queued"
  elif [ -n "$cell" ] && ! why=$($BENCH_ROOM_CMD 2>&1); then say "canary: the pair runs not queued, no Claude account has room${why:+: $why}"
  elif [ -n "$cell" ]; then while IFS=$'\t' read -r entry ids; do pair[$entry]=$ids; active+=("pair|$entry"); done <<<"$cell"; fi
  if [ -r "$BENCH_CANARY_LANES" ]; then
    CANARY_HOLDS=$($BENCH_HOLDS_CMD 2>/dev/null | jq -ce 'objects' 2>/dev/null) || CANARY_HOLDS=null   # the provider holds canary_source_why reads, once a top-up
    while read -r h m e _ <&3 || [ -n "$h" ]; do
      [ -n "$h" ] && [ "${h:0:1}" != "#" ] || continue
      label=$(canary_lane_label "$h" "$m" "$e") lane=$(canary_lane_name "$h" "$m" "$e")
      if [ -n "${lanes[$lane]:-}" ]; then say "canary: $label not queued, its slug is ${lanes[$lane]}'s"; continue; fi
      lanes[$lane]=$label
      if ! why=$(canary_lane_why "$h" "$m" "$e"); then say "canary: $label not queued, $why"; rc=1; continue; fi
      if [ "$h" = claude ]; then
        if ! why=$($BENCH_ROOM_CMD 2>&1); then say "canary: $label not queued, no Claude account has room${why:+: $why}"; continue; fi
      elif why=$(canary_source_why "$h" "$m"); then say "canary: $label not queued, $why"; continue
      fi
      active+=("$h|$m|$e")
    done 3<"$BENCH_CANARY_LANES"
  fi
  while [ "$left" -gt 0 ]; do
    round=0
    for entry in ${active[@]+"${active[@]}"}; do
      [ "$left" -gt 0 ] || break
      [ -z "${dead[$entry]:-}" ] || continue
      IFS='|' read -r h m e <<<"$entry"
      if [ "$entry" = ablation ]; then canary_ablation_take   # one cell a round, as one lane
      elif [ "$h" = pair ]; then only_ids=${pair[$m|$e]} CANARY_QUIET=1 canary_lane_queue claude "$m" "$e" 1 || { dead[$entry]=1; rc=1; continue; }; got=$CANARY_ADDED
      else CANARY_QUIET=1 canary_lane_queue "$h" "$m" "$e" 1 || { dead[$entry]=1; rc=1; continue; }; got=$CANARY_ADDED; fi
      [ "$got" -gt 0 ] || { dead[$entry]=1; continue; }   # the lane's week is all queued
      queued[$entry]=$(( ${queued[$entry]:-0} + got )); left=$(( left - got )); round=1
    done
    [ "$round" = 1 ] || break
  done
  for entry in ${active[@]+"${active[@]}"}; do
    [ -n "${queued[$entry]:-}" ] || continue
    IFS='|' read -r h m e <<<"$entry"
    say "canary: ${queued[$entry]} queued for $(canary_week)${h:+ ($(canary_lane_label "$h" "$m" "$e"))}"
  done
  CANARY_KNOWN='' CANARY_KNOWN_ON=''
  return "$rc"
}
