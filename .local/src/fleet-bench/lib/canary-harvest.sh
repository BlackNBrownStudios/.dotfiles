# shellcheck shell=bash
# fleet-bench lib/canary-harvest.sh: The canary harvest: merged PRs that added their own tests turned into canary tasks, each kept only when canary verify proves it.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# canary harvest [--days N] [--dry-run]: grows the canary set from real work, so every lane is graded on the same
# tasks in volume (the hand-made set is 26 tasks). For each project in BENCH_CANARY_HARVEST (content as data:
# per_week, per_run, retries, days, max_chars, pts, projects {project: stack}, stacks {stack: {tests, lay, name, cmd}}),
# it reads the commits on the checkout's main line in the last N days (`days`) whose subject ends in a PR number,
# newest first, and makes each a task: base its first parent, merge the commit, accept the test names it added
# (the stack's `name` regex over the added lines of its `tests` files, less any it removed), oracle.paths every
# file it added or changed that the stack's `lay` regex matches, oracle.cmd the stack's `cmd` with "{tests}"
# the test files and "{filter}" an anchored regex of the names, task the PR's title and body (so_pr_view), pts
# by its non-test lines changed (`pts`, the first bucket whose `lines` it fits). A PR with no test file, no new
# test, no other change, or past the last bucket is skipped. A task is kept only when `canary verify` passes on it
# (fails at base, passes at merge), at most `per_week` a week and `per_run` verify runs a pass, into
# BENCH_CANARY_HARVEST_DIR, which canary_tasks reads beside BENCH_CANARY_DIR. Each PR it decided on is one row
# in HARVEST_LOG {epoch, week, id, project, pr, kept, why[, retry]} and is never looked at again, except a verify
# that failed for any reason but a test passing at base (retry), tried `retries` times; a PR whose text could
# not be read is left for the next pass. A harvested task carries `harvested: <week>`, and the queue runs it
# once a lane (canary_lane_tasks), not every week. --dry-run prints each decision and verifies, writes and logs nothing.
canary_harvest() {
  local days='' dry='' cfg week kept left proj stack repo line sha num id i h_kept=0 h_ran=0 h_skip=0   # h_*: counted by harvest_one (dynamic scope)
  local -A seen=()   # the ids HARVEST_LOG has decided on, read once a pass (harvest_seen)
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days=${2:-}; [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "usage: fleet-bench canary harvest [--days N] [--dry-run]"; return 2; }; shift 2 ;;
      --dry-run) dry=1; shift ;;
      *) say "usage: fleet-bench canary harvest [--days N] [--dry-run]"; return 2 ;;
    esac
  done
  # A stack regex jq cannot compile fails here, not as "no test file changed" logged for every PR.
  cfg=$(jq -ce 'select(.projects and .stacks and (.per_week | numbers) and (.per_run | numbers)
    and all(.stacks[]; . as $s | "" | [test($s.tests), test($s.lay), test($s.name)] | length == 3))' "$BENCH_CANARY_HARVEST" 2>/dev/null) ||
    { say "harvest: $BENCH_CANARY_HARVEST is unreadable or not a harvest config"; report_outcome FAILED "$BENCH_CANARY_HARVEST unreadable"; return 1; }
  [ -n "$days" ] || days=$(jq -r '.days // 7' <<<"$cfg")
  week=$(canary_week)
  kept=0; [ ! -s "$HARVEST_LOG" ] || kept=$(jq -s --arg w "$week" 'map(select(.kept and .week == $w)) | length' "$HARVEST_LOG" 2>/dev/null) || kept=0
  # bounded: kept is a count
  left=$(jq -r --argjson k "$kept" '[.per_week - $k, .per_run] | min' <<<"$cfg")
  [ -n "$dry" ] || [ "$left" -gt 0 ] || { report_outcome NOOP "nothing to verify: week $week has $kept of per_week $(jq .per_week <<<"$cfg") kept, per_run $(jq .per_run <<<"$cfg")"; return 0; }
  [ -n "$dry" ] || [ "$BENCH_CANARY_HARVEST_DIR" != "$BENCH_CANARY_DIR" ] || { report_outcome FAILED "the harvest dir is the hand-made set's"; return 1; }
  declare -F so_pr_view >/dev/null || . "$BENCH_SO_LIB" || { report_outcome FAILED "$BENCH_SO_LIB unreadable"; return 1; }
  # A PR is decided once, except a verify that may have failed for the host's sake (retry), tried `retries` times.
  # bounded: n is the retries setting, one number
  if [ -s "$HARVEST_LOG" ]; then while read -r i; do seen[$i]=1; done < <(jq -rs --argjson n "$(jq '.retries // 2' <<<"$cfg")" \
    'group_by(.id)[] | select(any(.retry != true) or length >= $n) | .[0].id' "$HARVEST_LOG" 2>/dev/null); fi
  while IFS=$'\t' read -r proj stack; do
    repo=$(canary_repo_mapped "$proj") || { say "harvest: no checkout of $proj in $BENCH_PROJECT_MAP"; continue; }
    while read -r sha num; do
      [ -n "$dry" ] || [ "$h_ran" -lt "$left" ] || break 2
      id="$proj-pr$num"
      harvest_seen "$id" && continue
      harvest_one "$cfg" "$proj" "$stack" "$repo" "$sha" "$num" "$id" "$week" "$dry" </dev/null
    done < <(harvest_candidates "$repo" "$days")
  done < <(jq -r '.projects | to_entries[] | [.key, .value] | @tsv' <<<"$cfg")
  [ -z "$dry" ] || return 0
  line="kept $h_kept of $h_ran verified, $h_skip skipped (week $week: $((kept + h_kept)) of $(jq .per_week <<<"$cfg"))"
  say "harvest: $line"
  if [ "$h_kept" -gt 0 ]; then report_outcome WORKED "$line"; else report_outcome NOOP "$line"; fi
}

# harvest_seen <id> -> true when a pass already decided on its PR (canary_harvest's seen), or the task is in the set
harvest_seen() { [ -n "${seen[$1]:-}" ] || canary_task_file "$1" >/dev/null; }

# harvest_candidates <checkout> <days> -> "<sha> <pr number>" a line, newest first: the main line's commits
# (merge_proof_ref, else the checkout's HEAD) in the last <days> whose subject ends in "(#N)", a squash merge's
harvest_candidates() {
  local ref
  ref=$(merge_proof_ref "$1") || ref=HEAD
  git -C "$1" log --first-parent --since="$(( $(now) - $2 * 86400 ))" --until="$(now)" --format='%H %s' "$ref" 2>/dev/null |
    sed -nE 's/^([0-9a-f]{40}) .*\(#([0-9]+)\)$/\1 \2/p'
}

# harvest_one <cfg> <project> <stack> <checkout> <sha> <num> <id> <week> <dry> -> builds the task and decides on it:
# a skip is logged (said when dry), a task is verified and kept or logged BAD; counts in canary_harvest's h_kept, h_ran, h_skip
harvest_one() {
  local cfg=$1 proj=$2 stack=$3 repo=$4 sha=$5 num=$6 id=$7 week=$8 dry=$9 task why text k=false r=false
  task=$(harvest_task "$cfg" "$stack" "$repo" "$sha") || {
    h_skip=$((h_skip + 1))
    if [ -n "$dry" ]; then echo "skip $id: $task"; else harvest_log "$id" "$proj" "#$num" false "$task" "$week"; fi
    return 0; }
  text=$(so_pr_view "$num" "$repo" title,body,url '[.title, .body, .url] | @json' 2>/dev/null) && [ -n "$text" ] ||
    { say "harvest: $id: its PR could not be read, left for the next pass"; return 0; }
  # bounded: c is the harvest config, a few stacks
  task=$(jq -c --arg id "$id" --arg p "$proj" --arg w "$week" --slurpfile tx <(printf '%s\n' "$text") --argjson c "$cfg" '
    $tx[0] as $t | ($t[1] // "" | split("\n") | map(select(test("^(Item|Task|Review|After deploy|Dup|Split|assumed|Co-Authored-By):|Generated with"; "i") | not))
       | join(" ") | gsub("\\s+"; " ") | ltrimstr(" ")) as $body
    | {id: $id, project: $p, pr: ($t[2] // "" | sub("^https?://(github\\.com/)?"; "") | sub("/pulls?/(?<n>[0-9]+)$"; "#\(.n)")),
       task: ("\($t[0])\(if $body == "" then "" else ". \($body)" end)" | .[:$c.max_chars // 1500]), harvested: $w} + .' <<<"$task") ||
    { say "harvest: $id: its PR text is not usable, left for the next pass"; return 0; }
  if [ -n "$dry" ]; then echo "would verify $id: $(jq -r '"\(.pts) pts, \(.accept | length) new tests, lays \(.oracle.paths | length) files, runs \(.oracle.cmd | map(@sh) | join(" "))"' <<<"$task")"; return 0; fi
  h_ran=$((h_ran + 1))
  why=$(harvest_keep "$id" "$task") && { k=true; h_kept=$((h_kept + 1)); }
  # Only a test that passes at base is a final BAD; any other (a timeout, no worktree, the vendor link) is tried again.
  [ "$k" = true ] || [[ "$why" == *": base exit 0,"* ]] || r=true
  harvest_log "$id" "$proj" "$(jq -r .pr <<<"$task")" "$k" "$why" "$week" "$r"
}

# harvest_task <cfg> <stack> <checkout> <sha> -> the task's git half {base, merge, pts, accept, oracle} as JSON,
# or, rc 1, why the commit is no task
harvest_task() {
  local cfg=$1 st repo=$3 sha=$4 base files names lines pts tf
  st=$(jq -ce --arg s "$2" '.stacks[$s] | select(.tests and .lay and .name and .cmd)' <<<"$cfg") || { echo "no stack $2 in the harvest config"; return 1; }
  base=$(git -C "$repo" rev-parse -q --verify "$sha^1") || { echo "no parent"; return 1; }
  files=$(git -C "$repo" diff --no-renames --diff-filter=d --name-only "$base" "$sha") || { echo "no diff"; return 1; }
  # bounded: st is one stack of the harvest config, four regexes and a command
  mapfile -t tf < <(jq -Rr --argjson s "$st" 'select(length > 0 and test($s.tests))' <<<"$files")
  [ "${#tf[@]}" -gt 0 ] || { echo "no test file changed"; return 1; }
  # Each test name added (+) and not removed (-), with the file it was added in: {tests} names only those files.
  names=$(git -C "$repo" diff -U0 --no-renames "$base" "$sha" -- "${tf[@]}" |
    # bounded: st is one stack of the harvest config, four regexes and a command
    jq -Rsc --argjson s "$st" 'reduce (split("\n")[]) as $x ({f: null, r: []};
        if ($x | startswith("+++ b/")) then .f = $x[6:] elif ($x | startswith("+++ ") or startswith("--- ")) then .
        elif ($x | startswith("+") or startswith("-")) then (($x[1:] | capture($s.name)? | .n) // null) as $n
          | if $n then .r += [{f: .f, n: $n, add: ($x[:1] == "+")}] else . end
        else . end)
      | (.r | map(select(.add | not) | .n)) as $gone | [.r[] | select(.add and (.n | IN($gone[]) | not))] | unique_by(.n)')
  [ "$names" != '[]' ] || { echo "no new test"; return 1; }
  lines=$(git -C "$repo" diff --numstat --no-renames "$base" "$sha" |
    # bounded: st is one stack of the harvest config, four regexes and a command
    jq -Rs --argjson s "$st" '[split("\n")[] | split("\t") | select(length == 3 and (.[2] | test($s.lay) or test($s.tests) | not))
      | (.[0] | tonumber? // 0) + (.[1] | tonumber? // 0)] | add // 0')
  [ "$lines" -gt 0 ] || { echo "no change outside its tests"; return 1; }
  # bounded: l is a line count
  pts=$(jq -r --argjson l "$lines" 'first(.pts[] | select($l <= .lines) | .pts) // empty' <<<"$cfg")
  [ -n "$pts" ] || { echo "$lines lines changed outside its tests, past the last size"; return 1; }
  # bounded: st is one stack of the harvest config, p a point count
  jq -nc --argjson s "$st" --arg b "$base" --arg m "$sha" --slurpfile r <(printf '%s\n' "$names") \
    --argjson p "$pts" --rawfile f <(printf '%s' "$files") '
    ($r[0] | map(.f) | unique) as $t | ($r[0] | map(.n)) as $n
    | {base: $b, merge: $m, pts: $p, accept: $n,
       oracle: {paths: ($f | split("\n") | map(select(length > 0 and (test($s.lay) or test($s.tests)))) | unique),
                cmd: [$s.cmd[] | if . == "{tests}" then $t[] elif . == "{filter}" then
                      "^(" + ($n | map(gsub("(?<c>[\\]\\[\\\\.(){}*+?^$|])"; "\\\(.c)")) | join("|")) + ")$" else . end]}}' ||
    { echo "its task could not be built"; return 1; }
}

# harvest_keep <id> <task> -> verifies the task (canary_verify_task: fails at base, passes at merge) and writes it
# into BENCH_CANARY_HARVEST_DIR when it passes; prints verify's line, rc 1 when it is BAD
harvest_keep() {
  local out rc=0
  out=$(canary_verify_task "$2" 2>&1) || rc=$?
  # Written beside its name and moved in, so a killed pass never leaves a part-file every reader would refuse.
  [ "$rc" != 0 ] || { mkdir -p "$BENCH_CANARY_HARVEST_DIR" && printf '%s\n' "$2" > "$BENCH_CANARY_HARVEST_DIR/$1.json.tmp" &&
    mv "$BENCH_CANARY_HARVEST_DIR/$1.json.tmp" "$BENCH_CANARY_HARVEST_DIR/$1.json"; } || rc=1
  # canary_tasks is the one check of a task's shape: a file every reader would refuse is not kept.
  [ "$rc" != 0 ] || canary_tasks "$1" >/dev/null 2>&1 || { rm -f "$BENCH_CANARY_HARVEST_DIR/$1.json"; out="BAD $1: not a task canary_tasks reads"; rc=1; }
  printf '%s' "${out##*$'\n'}"
  return "$rc"
}

# harvest_log <id> <project> <pr> <kept> <why> <week> [retry] -> one decision row in HARVEST_LOG; retry true: harvest_seen tries it again
harvest_log() {
  mkdir -p "$DIR"
  # bounded: e is an epoch, k and r flags
  jq -nc --argjson e "$(now)" --arg w "$6" --arg i "$1" --arg p "$2" --arg pr "$3" --argjson k "$4" --arg y "$5" --argjson r "${7:-false}" \
    '{epoch: $e, week: $w, id: $i, project: $p, pr: $pr, kept: $k, why: $y} + if $r then {retry: true} else {} end' >> "$HARVEST_LOG"
}
