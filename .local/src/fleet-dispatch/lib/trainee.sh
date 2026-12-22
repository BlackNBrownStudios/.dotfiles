# shellcheck shell=bash
# fleet-dispatch lib/trainee.sh: The trainee rung: which rows a trainee may take, its floor start, batch review, and the ladder gates a direct run shares with it (direct_why, ladder_open_why). The row gate, the pool, and the patch, review and reject verbs are fleet src/dispatch/trainee_{gate,pool,verbs}.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# trainee_load -- the trainee block of lanes.yaml (`model-lane trainee`) in TRAINEE_CONF, read once in
# this shell so the checks route() runs in subshells reuse it; {} (no trainee lane) when it cannot be read.
trainee_load() {
  [ -z "${TRAINEE_CONF:-}" ] || return 0
  TRAINEE_CONF=$(model-lane trainee 2>/dev/null) && jq -e 'type == "object"' <<<"$TRAINEE_CONF" >/dev/null 2>&1 || TRAINEE_CONF='{}'
}

# trainee_harnesses -> the trainee harnesses (lanes.yaml candidates), one a line, least recently started
# first by model-lane's run log (`store trainee-harnesses`, P215). It is the order the floor walks the board
# in, each pick taken off it before the next harness walks it. In name order nim walked before
# opencode-go every pass and took the one row a pass held, so go started nothing from 2026-11-28 to
# 12-05 with its 2 slots free (ar-7624).
trainee_harnesses() {
  trainee_load
  { cat "$LANE_RUNS" 2>/dev/null || :; } | dispatch_store trainee-harnesses --conf "$TRAINEE_CONF"
}

# trainee_store <store op> [args] -- a trainee store op (fleet src/dispatch/trainee_gate.rs, trainee_pool.rs)
# under what its gate reads. trainee_load runs in this shell first; the exports stay in the subshell.
trainee_store() {
  trainee_load
  (export DISPATCH_KINDS DISPATCH_TRAINEE_REPOS DISPATCH_CLEANUP_PROJECTS DISPATCH_CLEANUP_NOT DISPATCH_PROJECT_MAP PROJECT_MAP_FILE \
     TRAINEE_CONF DISPATCH_HARNESSES="$HARNESSES" DISPATCH_LANE_RUNS="$LANE_RUNS"
   dispatch_store "$@")
}

# trainee_why <item json> [harness] -> why no trainee takes the item, rc 1, or nothing: the row's own tests
# (`store trainee-why`, trainee_gate.rs), and with a harness, a ladder slot open on it (ladder_open_why).
trainee_why() {
  trainee_store trainee-why ${2:+--harness "$2"} <<<"$1" || return 1
  [ -z "${2:-}" ] || ladder_open_why "$2"
}

# trainee_brief <item json> -- a trainee's run: the task, done in its worktree and left there, naming
# the trees its edits stay out of (`store trainee-brief`, trainee_gate.rs).
trainee_brief() { trainee_store trainee-brief <<<"$1"; }

# trainee_waiting -> the rows whose diff waits for a batch review, as item JSON lines: in review, a
# trainee's, their patch in TRAINEE_DIR, and no PR yet (an approved row whose PR has not merged is no
# new diff). A run on a fleet worker left its patch in the worker's TRAINEE_DIR, so it is fetched here
# first (trainee_fetch).
trainee_waiting() {
  active_items | jq -c 'select(.state == "review" and (.trainee // "") != "" and ((.pr // "") == ""))' |
    while IFS= read -r it; do
      [ -s "$TRAINEE_DIR/$(jq -r .slug <<<"$it").patch" ] || trainee_fetch "$it" || continue
      echo "$it"
    done
  return 0
}

# trainee_title <text> -> a title as trainee_landed compares it: lower case, with no <!-- --> comment, #tags,
# leading type(scope): or trailing (ar-N) and (#N) asides.
trainee_title() {
  sed -E -e 's/<!--.*-->//g; s/(^|[[:space:]])#[^[:space:]]+//g; s/^[[:space:]]*[A-Za-z]+(\([^)]*\))?!?:[[:space:]]*//' \
    -e ':a' -e 's/[[:space:]]*\((#[0-9]+|[A-Za-z]+-[0-9]+)\)[[:space:]]*$//' -e 'ta' -e 's/[[:space:]]+/ /g; s/^ //; s/[ .]*$//' <<<"$1" | tr '[:upper:]' '[:lower:]'
}

# trainee_landed <item json> -> owner/repo#N, the squash-merged PR on its project's origin/main since the
# trainee's base (TRAINEE_DIR/<slug>.base) whose subject is the row's title (trainee_title); rc 1 for none, a
# title of under TRAINEE_LANDED_WORDS words, or a base or repo it cannot read. A short title ("bump deps") is
# shared by unrelated PRs, and a PR naming the slug may be one phase of several, so neither is the proof. The fix of a row filed twice, or
# landed under another item, records no PR on it, so the row sat in review until a batch review found it
# by hand: ar-8238 by #5137 and ar-8240 by #5158, 3 days (ar-9100). It reads origin/main as fetched
# (trainee_drop_landed fetches it).
TRAINEE_LANDED_WORDS=5   # mechanism: the real twins (ar-8238, ar-8240) run 10 words and more
trainee_landed() {
  local slug dir base repo title subj
  slug=$(jq -r .slug <<<"$1")
  dir=$(project_repo_path "$(jq -r '.project // ""' <<<"$1")"); [ -n "$dir" ] && [ -d "$dir" ] || return 1
  base=$(head -n 1 "$TRAINEE_DIR/$slug.base" 2>/dev/null); [ -n "$base" ] || return 1
  title=$(trainee_title "$(item_headline "$1")"); [ "$(wc -w <<<"$title")" -ge "$TRAINEE_LANDED_WORDS" ] || return 1
  repo=$(url_repo "$(git -C "$dir" remote get-url origin 2>/dev/null)"); [[ "$repo" == */* ]] || return 1
  git -C "$dir" cat-file -e "$base^{commit}" 2>/dev/null || return 1
  while IFS= read -r subj; do
    [[ "$subj" =~ \(#([0-9]+)\)$ ]] && [ "$(trainee_title "$subj")" = "$title" ] || continue
    echo "$repo#${BASH_REMATCH[1]}"; return 0
  done < <(git -C "$dir" log --format=%s "$base..origin/main" 2>/dev/null)
  return 1
}

# trainee_drop_landed <item json lines> -- drop each waiting row whose fix is already on main (trainee_landed)
# with agent-queue drop --done-by, so its row closes as done; its trainee run is filed unrated (already-fixed:
# a diff that duplicates main is no reject) and its patch goes. A drop that fails leaves the row waiting, logged.
# Rc 0 when it dropped one, so the caller reads the waiting rows again. Each project's origin is fetched once,
# bounded by FLEET_FETCH_SECS, and not on a dry run.
trainee_drop_landed() {
  local it slug pr run why err dir dropped=1
  while IFS= read -r dir; do
    [ -n "$dir" ] && [ "$DRY" != 1 ] || continue
    GIT_TERMINAL_PROMPT=0 timeout "$FLEET_FETCH_SECS" git -C "$dir" fetch -q origin main </dev/null 2>/dev/null ||
      logline "trainee floor: could not fetch origin main in $dir; its rows are read against origin/main as last fetched"
  done < <(jq -r '.project // empty' <<<"$1" | sort -u | while IFS= read -r p; do project_repo_path "$p"; echo; done)
  # The rows on fd 3, so a command in the loop that reads stdin cannot eat the next one.
  while IFS= read -r -u 3 it; do
    [ -n "$it" ] || continue
    pr=$(trainee_landed "$it") || continue
    slug=$(jq -r .slug <<<"$it")
    why="its fix landed on main by $pr after trainee $(jq -r .trainee <<<"$it")'s base, so its diff duplicates main"
    if [ "$DRY" = 1 ]; then say "trainee floor: would drop $slug: $why"; continue; fi
    if ! err=$(agent-queue drop "$slug" --done-by "$pr" --why "$why" 2>&1); then
      err="$pr looks like its fix, but agent-queue drop refused it: ${err//$'\n'/; }"
      say "trainee floor: $slug still waits for review: $err"; logline "trainee floor: $slug still waits for review: $err"; continue
    fi
    run=$(jq -r '.lane_run // empty' <<<"$it")
    [ -z "$run" ] || model-lane outcome "$run" unrated --why "$why" --cause already-fixed >/dev/null 2>&1 ||
      logline "model-lane outcome $run unrated failed; $slug's drop reason is on its item only"
    rm -f "$TRAINEE_DIR/$slug.patch" "$TRAINEE_DIR/$slug.base"
    say "trainee floor: dropped $slug: $why"; logline "trainee floor: dropped $slug: $why"
    dropped=0
  done 3<<<"$1"
  return "$dropped"
}

# trainee_fetch <item json> -- copy the patch and base a trainee run on the item's fleet worker (host:)
# left in that worker's TRAINEE_DIR into this one's; rc 1, the files untouched, when it ran here, the
# worker does not answer, or it holds no patch.
trainee_fetch() {
  local host slug tmp
  IFS=$'\t' read -r host slug < <(jq -r '[.host // "", .slug] | @tsv' <<<"$1")
  [ -n "$host" ] && [ "$host" != "${FLEET_HOST:-}" ] || return 1
  mkdir -p "$TRAINEE_DIR" || return 1
  tmp="$TRAINEE_DIR/$slug.fetch.$$"
  fleet_host_run "$host" fleet-dispatch trainee-patch "$slug" >"$tmp" 2>/dev/null && [ -s "$tmp" ] &&
    tail -n +2 "$tmp" >"$tmp.patch" && [ -s "$tmp.patch" ] && head -n 1 "$tmp" >"$TRAINEE_DIR/$slug.base" &&
    mv -f "$tmp.patch" "$TRAINEE_DIR/$slug.patch" || { rm -f "$tmp" "$tmp.patch"; return 1; }
  rm -f "$tmp"
  logline "trainee: fetched $slug's patch from $host"
}

# trainee_review_task <item json> <trainee> <base> <patch> <task key> -> one row's part of a batch
# review's brief (trainee_batch_task).
trainee_review_task() {
  local slug repo t3=''
  slug=$(jq -r .slug <<<"$1")
  repo=$(project_repo_path "$(jq -r '.project // ""' <<<"$1")")
  # A tier-3 row lands behind agent-land's review_gate, so its review says so up front.
  [ "$(item_tier "$1")" != 3 ] || t3=" This row is tier 3: before landing, run /code-review high on the PR, fix or answer each finding, and add the PR body line \"Review: /code-review high, <what it found and what you did>\", which agent-land requires."
  cat <<EOF
## Queue item $slug

The trainee $2 ran this row in a sandbox, on base $3 of ${repo:-its project repo}, and could not commit. Its whole change is the patch $4.$t3

The row it was given:
$(jq -r .task <<<"$1")

- Approve: cut a worktree of ${repo:-the repo} off origin/main, \`git apply --3way $4\`, make the small fixes, and take it to landed by the one-shot skill from its step 3a (final-pass, validate, PR, land). The PR body carries the lines "Item: $slug"${5:+, "Task: $5"} and "Trainee: $2, approved by review". Before landing, record what you changed: \`agent-queue set $slug review_fix=none\` when the patch landed as it was, \`review_fix=small\` when you fixed or added something on top. Land with \`agent-land <N> --item $slug\`.
- Reject: \`fleet-dispatch trainee-reject $slug --why "<one line: what was wrong>"\`. The row goes back to the normal queue, on claude.
EOF
}

# trainee_batch_task <batch slug> <item json lines> -> a batch review item's whole brief (item_brief
# passes it as it stands): one part a waiting row, made when the batch is filed and started.
trainee_batch_task() {
  local it trn
  cat <<EOF
This is agent-queue item $1. Review each diff the trainees left below, one at a time, and land it or send its row back: one PR per approved row.

Approve only when the diff does the row correctly and fully and needs at most small fixes; anything more is a reject, so the trainee's record stays true. When every row below is landed or sent back, \`agent-queue move $1 done --status ok --why "<what you reviewed>, no PR of its own"\`.
EOF
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    trn=$(jq -r .trainee <<<"$it")
    echo
    trainee_review_task "$it" "$trn" "$(cat "$TRAINEE_DIR/$(jq -r .slug <<<"$it").base" 2>/dev/null || echo unknown)" \
      "$TRAINEE_DIR/$(jq -r .slug <<<"$it").patch" "$(cut -d$'\x1f' -f4 <<<"$(item_board_row "$it")")"
  done <<<"$2"
}

# trainee_batch_headless <batch slug> -> what a batch review on a headless harness (the reviewer_fallback,
# trainee_reviewer_pin) adds to its brief: no slash commands, so the one-shot skill is read, and a tier-3
# row stops at its open PR, since agent-land's review_gate wants the Review line /code-review high writes.
# own_parked_pr gives that green PR a claude lander, as it does any headless tier-3 run's (item_brief --pr-only).
trainee_batch_headless() {
  cat <<EOF

You run headless: no slash commands and no human at the pane. Where a row says to take it to landed by the one-shot skill, read ~/.claude/skills/one-shot/SKILL.md and follow it from step 3a. A tier-3 row cannot land from here: agent-land wants the Review line that /code-review high writes, which you cannot run, and you never write that line yourself. Approve one as far as its open PR (the one-shot skill's --pr-only), then \`agent-queue set <slug> review_fix=<none|small> pr=<owner>/<repo>#<N>\` and leave its item in review: once its checks are green, dispatch starts a Claude lander that reviews and lands it. A row at its open PR counts as done for this batch, so close $1 as above once each row is landed, at its open PR, or sent back.
EOF
}

# trainee_floor_why -> FLOOR_WHY, why the trainee floor is shut now (no trainee: lane, else floor_gate's
# answer on the trainee's own resources, TRAINEE_GATE=1: the agent-hold, the gateway and the
# GitHub budget; no Claude account, no load here), empty when it may start; trainee-pool reads it too,
# so the readout and the pass say one thing.
trainee_floor_why() {
  trainee_load
  jq -e '[.candidates[]?.harness] | length > 0' <<<"$TRAINEE_CONF" >/dev/null 2>&1 ||
    { FLOOR_WHY="lanes.yaml has no trainee: lane (model-lane trainee)"; return 0; }
  TRAINEE_GATE=1 floor_gate
}

# trainee_floor_log <why> [<cause>] -- a line on why the trainee floor started no trainee run, or none on some harness, or
# what the batch review did or why it was not filed: said, and written to the journal (logline) except on a dry run. The
# cause, <why> when not given, goes to TRAINEE_FLOOR_LOG (trainee_floor_record): give one without the load, age or slug a
# pass changes, so a steady cause is one line a day; an empty one records nothing (a batch filed is no floor cause). Said
# alone, the lines of 2026-12-02 (0 trainee runs) and 12-06 were lost (ar-8512), and 12-14 to 12-15 held every trainee at
# max_waiting with no batch filed and no journal line on why (ar-10581).
trainee_floor_log() { say "trainee floor: $1"; [ "$DRY" = 1 ] || { logline "trainee floor: $1"; [ -z "${2-$1}" ] || trainee_floor_record "${2-$1}"; }; }

# trainee_floor_record <why> -- a {ts, host, why} line in TRAINEE_FLOOR_LOG unless this host recorded the same why this UTC
# day, so a steady cause is one line a day, not one a pass, even when a pass logs two causes in turn; lines older than
# TRAINEE_FLOOR_KEEP_DAYS go. The journal holds only the lease holder's lines and rolls: 12-06 and 12-10 landed no trainee
# run and no journal kept why, while this file syncs with the store and the scorecard reads each day's causes (ar-10582).
trainee_floor_record() {
  local now host=${FLEET_HOST:-$(hostname)} line
  now=$(date -u +%FT%TZ)
  jq -enR --arg h "$host" --arg d "${now%%T*}" --arg w "$1" \
    'any(inputs | fromjson? | objects; .host == $h and (.ts // "")[0:10] == $d and .why == $w)' \
    "$TRAINEE_FLOOR_LOG" >/dev/null 2>&1 && return 0
  line=$(jq -cn --arg ts "$now" --arg h "$host" --arg w "$1" '{ts: $ts, host: $h, why: $w}') || return 0
  { jq -cR --arg c "$(date -u -d "-$TRAINEE_FLOOR_KEEP_DAYS days" +%F)" 'fromjson? | objects | select((.ts // "")[0:10] >= $c)' "$TRAINEE_FLOOR_LOG" 2>/dev/null
    printf '%s\n' "$line"; } > "$TRAINEE_FLOOR_LOG.$$" && mv -f "$TRAINEE_FLOOR_LOG.$$" "$TRAINEE_FLOOR_LOG" || rm -f "$TRAINEE_FLOOR_LOG.$$"
}

# trainee_floor_start -- keep the trainee slots busy (each source's room, lanes.yaml max_waiting) past the
# pace target: the free keys sat at 0% on 11-18 while every pass ran over it. First the owner of a
# trainee's PR (trainee_land_start), else the batch review (trainee_batch_start), one trainee review
# live at a time, then one start a pass on each trainee harness with a slot, least recently run first (trainee_harnesses): the first queued
# row it takes (trainee_queued_pick), else the top-ranked board row it takes (trainee_board_pick),
# promoted and started in the same step, so no promoted row waits in the queue. The gate still holds
# it, route still needs the trainee's source room, and each pass says why the floor is shut when it
# is (trainee_floor_log): a silent starved floor goes unseen. Rc FLOOR_SHUT when nothing started.
# Off with lanes.yaml trainee `candidates: []`.
trainee_floor_start() {
  local before=${STARTED:-0} why h hs=() shut=() dry=() queued board='' bread=0 bfail=0 it c key rc cwhy='' cwait="this machine's pace" slots="the trainee slots still fill"
  trainee_load
  mapfile -t hs < <(trainee_harnesses)
  trainee_floor_why; why=$FLOOR_WHY
  # No trainee lane (candidates: []) is the floor's off switch: nothing of it starts, claude's part included.
  [ "${#hs[@]}" -gt 0 ] || { rm -f "$TRAINEE_DRY"; trainee_floor_log "shut, $why"; return "$FLOOR_SHUT"; }
  # The batch review and a trainee PR's owner run on claude under claude's own gates (hold, restore walk, github budget,
  # this machine's pace, readable account usage), never FLOOR_WHY's gateway or cluster gate (ar-10580). With no account
  # room the owner waits in route and the batch review goes to reviewer_fallback (trainee_reviewer_pin).
  [ -z "$why" ] || { slots="the trainee floor is shut"; cwhy=$(TRAINEE_GATE=1 gate); [ -z "$cwhy" ] || cwait=$cwhy; }; cwhy=${cwhy:-$(machine_here_why)}
  [ -n "$cwhy" ] || { cwhy=$(acct_room; [ $? = 2 ] && printf 'account usage unreadable (%s)' "$ACCT_WHY"); cwait="unreadable account usage"; }
  if [ -n "$cwhy" ]; then rc=$FLOOR_SHUT
    [ -z "$(trainee_waiting)$(trainee_land_items)" ] || trainee_floor_log "the batch review and a trainee PR's owner (claude) wait: $cwhy; $slots" "the batch review and a trainee PR's owner (claude) wait on $cwait"
  else
    trainee_land_start; rc=$?
    case "$rc" in 0 | "$FLOOR_SHUT") ;; *) trainee_floor_log "a trainee PR's owner did not start (rc $rc); $slots" ;; esac
    trainee_batch_start; rc=$?
  fi
  # A batch that could not be filed or started is logged, never the end of the pass (the queue may be locked).
  case "$rc" in 0 | "$FLOOR_SHUT") ;; *) trainee_floor_log "the batch review did not file or start (rc $rc); $slots" ;; esac
  # A shut floor is no dry pool: its hold or gate is what starved and the Stopped line name.
  [ -z "$why" ] || { rm -f "$TRAINEE_DRY"; trainee_floor_log "shut, $why"; [ "${STARTED:-0}" -gt "$before" ] || return "$FLOOR_SHUT"; return 0; }   # mechanism: an unset STARTED is no start yet
  pass_queue && queued=$NEXT_QUEUED || { trainee_floor_log "the queue's runnable items could not be read"; settle FAILED "trainee floor: the queue's runnable items could not be read"; return 1; }
  local nb refused; refused=$(scratch_mktemp) || return 1
  for h in "${hs[@]}"; do
    why=$(trainee_pass_why "$h") || { shut+=("$why"); continue; }
    it=$(trainee_queued_pick "$h" "$queued")
    if [ -z "$it" ]; then
      [ "$bread" = 1 ] || { board=$(trainee_rows) || { trainee_floor_log "the board read failed"; bfail=1; }; bread=1; }
      : >"$refused"
      c=$(trainee_board_pick "$h" "$board" "$refused")
      if [ -s "$refused" ]; then
        # a failed filter keeps the board as read: an empty one would mark every later harness dry
        if nb=$(jq -c --rawfile r "$refused" '($r | split("\n") | map(select(. != "") | {(.): true}) | add // {}) as $x
          | select($x[(.project // "") + "\t" + (.key // "")] | not)' <<<"$board"); then board=$nb
        else say "trainee floor: the refused-row filter failed; the board stays as read"; fi
      fi
      [ -n "$c" ] || { shut+=("$h has a slot, and no queued or board row is one it takes"); dry+=("$h"); continue; }
      key=$(jq -r .key <<<"$c")
      board=$(jq -c --arg k "$key" --arg p "$(jq -r .project <<<"$c")" 'select(.key != $k or .project != $p)' <<<"$board")
      if [ "$DRY" = 1 ]; then say "trainee floor: would promote $(jq -r .project <<<"$c") row $key and start it on $h"; continue; fi
      PROMOTED=''
      promote "$c" "$(jq -r '[if .cleanup == 0 then "cleanup" else empty end, if .tier then "tier\(.tier)" else empty end] | join(" ")' <<<"$c")" \
        "$(row_task "$c")" >/dev/null && [ -n "$PROMOTED" ] || { shut+=("$h: could not promote row $key"); continue; }
      it=$(agent-queue show "$PROMOTED" --json --points)
      say "trainee floor: promoted row $key to queue item $PROMOTED for $h"
    fi
    trainee_start_one "$h" "$it" || { rc=$?; rm -f "$refused"; return "$rc"; }
    queued=$(jq -c --arg s "$(jq -r .slug <<<"$it")" 'select(.slug != $s)' <<<"$queued")
  done
  rm -f "$refused"
  [ "${#shut[@]}" -eq 0 ] || { why=$(printf '%s; ' "${shut[@]}"); trainee_floor_log "${why%; }"; }
  # Each harness with a slot and no row it takes is dry since the first pass that found it so, one line
  # a harness; a harness that started or was shut for another reason drops its line. starved reads the
  # ages. A failed board read says nothing about the pool, so it leaves the marks as they were. On
  # 2026-11-23 it ran dry at 06:21 with free slots on go and ocfree, and nothing said so (ar-4739).
  [ "$DRY" = 1 ] || [ "$bfail" = 1 ] || trainee_dry_mark "${dry[@]}"
  [ "${STARTED:-0}" -gt "$before" ] || return "$FLOOR_SHUT"
}

# trainee_start_one <harness> <item json> -- start the harness's pick (start_items); a pick that did not start adds
# why to the caller's shut list, which start_items said on stdout alone. Rc start_items', its floor line written
# first when that ends the pass.
trainee_start_one() {
  local t_slug t_sb=${STARTED:-0} t_nr=${#NO_ROUTE[@]} t_sf=${START_FAILED:-} rc why   # mechanism: no start counted yet is none
  local PICK_WHY=''   # this start's own pick_item sets it; an earlier pick's why is not this pick's
  t_slug=$(jq -r .slug <<<"$2")
  TRAINEE_PASS=1 TRAINEE_HARNESS=$1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$2" 1; rc=$?
  [ "$rc" = 0 ] || { trainee_floor_log "$1: the start of $t_slug ended the pass (rc $rc)"; return "$rc"; }
  [ "${STARTED:-0}" -eq "$t_sb" ] && [ "$DRY" != 1 ] || return 0   # mechanism: no start counted yet is none
  if [ "${#NO_ROUTE[@]}" -gt "$t_nr" ]; then why="no source with room: ${ROUTE_WHY:-${NO_ROUTE[-1]}}"
  elif [ "${START_FAILED:-}" != "$t_sf" ]; then why=${START_FAILED_WHY:-its launch failed}
  elif [ -n "${PICK_WHY:-}" ]; then why=$PICK_WHY
  else why="its start went no further (another start took it, its project is hidden here, or account usage is unreadable)"; fi
  shut+=("$1: $t_slug did not start, $why")
}

# trainee_dry_mark <harness>... -- TRAINEE_DRY holds one "<harness> TAB <epoch>" line for each harness
# named: its old epoch when it was dry already, else now. Every other harness's line goes, and with
# none named the file goes.
trainee_dry_mark() {
  local h since out=''
  [ "$#" -gt 0 ] || { rm -f "$TRAINEE_DRY"; return 0; }
  for h in "$@"; do
    since=$(awk -F'\t' -v h="$h" '$1 == h && $2 ~ /^[0-9]+$/ { print $2; exit }' "$TRAINEE_DRY" 2>/dev/null)
    out+="$h"$'\t'"${since:-$(date +%s)}"$'\n'
  done
  mkdir -p "${TRAINEE_DRY%/*}" && printf '%s' "$out" >"$TRAINEE_DRY.tmp" && mv "$TRAINEE_DRY.tmp" "$TRAINEE_DRY"
}

# trainee_queued_pick <harness> <item json lines> -> the first queued item, in queue order, the harness's
# trainees may run (`store trainee-queued-pick`, trainee_pool.rs).
trainee_queued_pick() { trainee_store trainee-queued-pick --harness "$1" <<<"$2"; }

# trainee_board_pick <harness> <row json lines> [refused file] -> the top-ranked board row the harness's
# trainees take; each row no trainee takes is appended to the file as `<project> TAB <key>`
# (`store trainee-board-pick`, trainee_pool.rs).
trainee_board_pick() { trainee_store trainee-board-pick --harness "$1" ${3:+--refused "$3"} <<<"$2"; }

# trainee_walk_env -- export what the candidate walk and the pool read over it (trainee-rows,
# trainee-pool): call it in the subshell that runs the op, after load_gates.
trainee_walk_env() { walk_env; export TRIAGE_SPENT_FILE TRIAGE_SPENT_STALE_MIN TRIAGE_ROUTES; }

# trainee_rows -> the open agent rows the floor draws from, one JSON line each in rank order, each with
# its area and full brief (`store trainee-rows`, trainee_pool.rs).
trainee_rows() {
  load_gates >&2 # a failed gate read is said, not written into the rows
  (trainee_walk_env
   printf '%s\x1d\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store trainee-rows --today "$DISPATCH_TODAY")
}

# trainee_pass_why <harness> -> rc 1 with why the floor passes over the harness (no lane sandbox, or
# ladder_open_why: its source shut, a provider hold, max_waiting), else rc 0. The floor and trainee-pool share it.
trainee_pass_why() {
  [ -n "$(harness_sandbox "$1")" ] || { echo "$1 runs in no lane sandbox"; return 1; }
  ladder_open_why "$1"
}

# trainee_route_holds <harness>... -> a JSON object, source -> why, for each source one of whose trainee routes
# is refused (ladder_route_why, the floor's own answer), so trainee-pool shows that source shut until the
# route's window resets and the readout and the pass say one thing (ar-7867).
trainee_route_holds() {
  local held='{}' src h why
  for h; do
    src=$(harness_source "$h"); [ -n "$src" ] || continue
    why=$(ladder_route_why "$h") || held=$(jq -c --arg s "$src" --arg w "${why#"$src: "}" '. + {($s): $w}' <<<"$held")
  done
  printf '%s\n' "$held"
}

# cmd_trainee_pool [--json] -- what the trainee floor draws from, how many a trainee takes, how many each
# refusal turns away, and per source its slots and each harness's next row (`store trainee-pool`,
# trainee_pool.rs). The floor's own gates are bash, so their answers go in: floor_gate's (trainee_floor_why),
# why each harness is passed over (trainee_pass_why) and each source a route holds (trainee_route_holds).
cmd_trainee_pool() {
  local hs=() h why pass='' queued rooms held
  trainee_load; load_kinds
  mapfile -t hs < <(trainee_harnesses)
  queued=$(queued_items) || { echo "trainee pool: the queue's runnable items could not be read, so no next pick shows" >&2; return 1; }
  for h in "${hs[@]}"; do
    why=$(trainee_pass_why "$h") && why=''
    pass+=$(jq -nc --arg h "$h" --arg w "$why" '{harness: $h, why: (if $w == "" then null else $w end)}')
  done
  # The floor's room read (ACCT_ROWS), when it made one, gives the sources their slots.
  rooms=$(acct_rows)
  trainee_floor_why
  held=$(trainee_route_holds "${hs[@]}")
  load_gates >&2
  (trainee_walk_env
   printf '%s\x1d\x1d%s\x1d%s\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" "$queued" "$rooms" |
     trainee_store trainee-pool --today "$DISPATCH_TODAY" --floor-why "$FLOOR_WHY" --held "$held" \
       --pass "$(jq -sc . <<<"$pass")" -- "$@")
}

# trainee_batch_start -- file and start one review of every waiting diff (trainee_waiting) once lanes.yaml
# trainee `review_batch` of them wait (1 by default: each as it comes), one waits while a trainee holds
# its max_waiting diffs, or the oldest has waited DISPATCH_TRAINEE_REVIEW_HOURS since it moved to review, so
# no slot and no diff stalls on a short batch: state read each pass, no timer. No other is filed while a
# batch item is open, nor while a trainee PR's owner runs (trainee_review_live). A batch item still
# queued (its start failed, say no account had room) is started here again each pass, never left to the
# normal queue, whose cap would hold it behind the pace target. Its brief is made from
# the waiting patches as it is filed (trainee_batch_task); it runs on claude at the reviewer lane's model
# while an account has room, else on lanes.yaml trainee `reviewer_fallback` (trainee_reviewer_pin, asked
# again each pass it is started). A row whose fix landed on main since its trainee's base is dropped before
# a new batch counts it (trainee_drop_landed). Rc FLOOR_SHUT when none is due.
trainee_batch_start() {
  local waiting n want max full='' h open slug model live oldest age=-1 aged why='' batch
  waiting=$(trainee_waiting); n=$(grep -c . <<<"$waiting" || true)
  [ "$n" -gt 0 ] || return "$FLOOR_SHUT"
  batch=$(agent-queue list --json --points --state active 2>/dev/null | jq -c 'select((" " + (.tags // "") + " ") | contains(" trainee-batch "))')
  if [ -n "$batch" ] && jq -se 'any(.[]; .state != "queued")' <<<"$batch" >/dev/null; then
    trainee_floor_log "$n diff(s) wait for the batch review already open"; return "$FLOOR_SHUT"
  fi
  live=$(trainee_review_live)
  [ -z "$live" ] || { trainee_floor_log "$n diff(s) wait while $live, the trainee review running, finishes"; return "$FLOOR_SHUT"; }
  if [ -n "$batch" ]; then
    batch=$(head -n 1 <<<"$batch"); slug=$(jq -r .slug <<<"$batch")
    if [ "$DRY" = 1 ]; then trainee_floor_log "would start $slug, the batch review still queued"; return "$FLOOR_SHUT"; fi
    local before=${STARTED:-0} rc
    # Started as the pin leaves it: the item read above predates it.
    trainee_reviewer_pin "$slug" && batch=$(agent-queue show "$slug" --json --points) ||
      { trainee_floor_log "could not pin $slug to its reviewer"; return 1; }
    BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$batch" 1; rc=$?
    [ "${STARTED:-0}" -gt "$before" ] || trainee_floor_log "$slug, the batch review still queued, did not start this pass"
    return "$rc"
  fi
  if trainee_drop_landed "$waiting"; then
    waiting=$(trainee_waiting); n=$(grep -c . <<<"$waiting" || true)
    [ "$n" -gt 0 ] || return "$FLOOR_SHUT"
  fi
  want=$(jq -r '.review_batch // 1' <<<"$TRAINEE_CONF"); max=$(jq -r '.max_waiting // 2' <<<"$TRAINEE_CONF")
  for h in $(jq -r '[.candidates[]?.harness] | unique[]' <<<"$TRAINEE_CONF"); do
    open=$(ladder_counts "$h") && [ "$open" -ge "$max" ] && { full=$h; break; }
  done
  oldest=$(jq -sr 'map(.review // empty) | min // empty' <<<"$waiting")
  [ -z "$oldest" ] || { oldest=$(date -d "$oldest" +%s 2>/dev/null) && age=$(( ($(date +%s) - oldest) / 3600 )); }
  [ "$age" -ge 0 ] && aged="${age}h" || aged=unknown
  if [ -n "$full" ]; then why=", as $full holds its max_waiting diffs"
  elif [ "$n" -lt "$want" ] && [ "$DISPATCH_TRAINEE_REVIEW_HOURS" -gt 0 ] && [ "$age" -ge "$DISPATCH_TRAINEE_REVIEW_HOURS" ]; then
    why=", as the oldest has waited ${age}h (DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS)"
  fi
  [ "$n" -ge "$want" ] || [ -n "$why" ] ||
    { trainee_floor_log "$n of review_batch $want diffs wait, the oldest $aged of DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS, and no trainee holds its max_waiting diffs" "$n of review_batch $want diffs wait, none past DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS, and no trainee holds its max_waiting diffs"; return "$FLOOR_SHUT"; }
  model=$(jq -r '.reviewer_model // empty' <<<"$TRAINEE_CONF")
  [ -n "$model" ] || { trainee_floor_log "$n diff(s) wait, and lanes.yaml names no trainee reviewer"; return "$FLOOR_SHUT"; }
  slug="trainee-batch-$(date +%Y%m%d-%H%M%S)"
  if [ "$DRY" = 1 ]; then trainee_floor_log "would file and start $slug, a review of $n diff(s)"; return "$FLOOR_SHUT"; fi; unset NEXT_QUEUED   # the batch filed below changes the queue (pass_queue)
  # A batch ends in verdicts on other runs' PRs, never a PR of its own: kind check, so its close reads unrated, not no-pr (ar-8838).
  AGENT_QUEUE_START=0 agent-queue add --from trainee --project "$(head -n 1 <<<"$waiting" | jq -r .project)" --priority high \
    --tags "trainee-review trainee-batch tier1" --slug "$slug" --title "check(trainee): review $n trainee diff(s)" \
    -- "$(trainee_batch_task "$slug" "$waiting")" >/dev/null &&
    trainee_reviewer_pin "$slug" || { trainee_floor_log "could not file $slug" "could not file the batch review"; return 1; }
  trainee_floor_log "$slug reviews $n diff(s)$why" ""
  BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$(agent-queue show "$slug" --json --points)" 1
}

# trainee_reviewer_pin <batch slug> -- pin the batch review to the harness that reviews it this pass:
# claude at the reviewer lane's model while an account has room (acct_room, the answer start_item gets),
# else lanes.yaml trainee `reviewer_fallback` (codex:sol), so a spent Claude week stalls neither the
# review nor the trainee slots its waiting diffs hold (plan trainee-steady-queue P4). Unreadable usage
# (acct_room rc 2) stays on claude, since start_item holds every start then. With no fallback it stays on
# claude and waits for room, as before. `routed=` is cleared, so item_pinned reads the pin as one.
trainee_reviewer_pin() {
  local slug=$1 h=claude m fb ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 rc=0
  m=$(jq -r '.reviewer_model // empty' <<<"$TRAINEE_CONF")
  fb=$(jq -r '.reviewer_fallback // empty | select(.harness and .model) | "\(.harness):\(.model)"' <<<"$TRAINEE_CONF" 2>/dev/null)
  if [ -n "$fb" ]; then
    acct_room || rc=$?
    if [ "$rc" = 1 ]; then
      h=${fb%%:*} m=${fb#*:}
      say "trainee floor: $slug, the batch review, goes to $h ($m), lanes.yaml trainee reviewer_fallback: no Claude account has room (${ACCT_WHY:-no reason given})"
    fi
  fi
  agent-queue set "$slug" "agent=$h" "model=$m" routed= >/dev/null
}

# trainee_review_live -> the slug of the trainee review session running now, or nothing: a batch review,
# or the lander or fix-ci session of a trainee's PR (own_parked_pr stamps its pr_owner). The trainee
# floor runs one at a time past the pace target, so Claude spends at most one session on trainee output.
trainee_review_live() {
  agent-queue list --json --state running 2>/dev/null |
    jq -rn 'first(inputs | select(((" " + (.tags // "") + " ") | contains(" trainee-batch ")) or ((.trainee // "") != "" and (.pr_owner // "") != ""))) | .slug'
  return 0
}

# trainee_land_items -> the queued lander and fix-ci items of trainee PRs, one json line each.
trainee_land_items() {
  agent-queue list --json --points --state queued 2>/dev/null | jq -c 'select((.trainee // "") != "" and (.pr_owner // "") != "" and (.pr // "") != "")'
}

# trainee_land_start -- start one queued lander or fix-ci session of a trainee's PR, the first nothing
# holds (own_parked_pr requeued it), on the trainee floor, past the pace target as the batch review is,
# while no trainee review runs (trainee_review_live): #2639, a green trainee PR, waited a day behind the old
# queue cap and the target, and no trainee run counts until its PR lands. Rc FLOOR_SHUT when none starts.
trainee_land_start() {
  local items live
  items=$(trainee_land_items)
  [ -n "$items" ] || return "$FLOOR_SHUT"
  live=$(trainee_review_live)
  [ -z "$live" ] || { say "trainee floor: $(grep -c . <<<"$items") trainee PR session(s) wait while $live, the trainee review running, finishes"; return "$FLOOR_SHUT"; }
  BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$items" 1
}

# trainee_dry <cut epoch> -> one line per harness dry since before <cut>: it had a slot and found no
# queued or board row it takes on every pass since (TRAINEE_DRY, trainee_dry_mark), so its free key
# sit idle. A dry pool is a supply level no run start clears: starved prints it beside the dead holds, and it trips nothing.
trainee_dry() {
  local h since
  [ -s "$TRAINEE_DRY" ] || return 0
  while IFS=$'\t' read -r h since; do
    [[ "$since" =~ ^[0-9]+$ ]] && [ "$since" -le "$1" ] || continue
    echo "trainee pool dry since $(date -d "@$since" '+%F %H:%M'): $h had a slot and no queued or board row a trainee takes (fleet-dispatch trainee-pool names each refusal)"
  done <"$TRAINEE_DRY"
}

# direct_why <item json> <harness> <model> <verdict> -> why the pair cannot run the item directly, rc 1,
# or nothing. A trainee pair that model-lane score promoted for a class (the ladder's third rung) is in
# the verdict's `direct` for that class, apart from a lane's `promoted`, which is no licence to land
# unreviewed; it runs a row `store ladder-row-why` (trainee_gate.rs) lets through, of any #pts, still in its sandbox, tier-capped
# and inside the harness's ladder slots (ladder_open_why), and its diff lands on CI with no review (the direct-land verb, fleet src/dispatch/direct.rs).
direct_why() {
  local it="$1" pair="$2:$3" verdict="${4:-}"
  [ -n "$(harness_sandbox "$2")" ] || { echo "$2 runs in no lane sandbox"; return 1; }
  jq -e --arg p "$pair" 'any(.direct[]?; . == $p)' <<<"${verdict:-null}" >/dev/null 2>&1 ||
    { echo "model-lane promoted $pair for no class of this item"; return 1; }
  trainee_store ladder-row-why --who "a direct run" <<<"$it" || return 1
  ladder_open_why "$2"
}

# ladder_counts <harness> -> the rows a ladder run took on the harness (trainee: or direct:) whose run has
# ended and that wait, in review or on an ask, to be landed or sent back; rc 1 when the queue is unreadable.
# A waiting diff spends nothing on its source, so it holds no live slot (trainee-steady-queue P1); the live
# ones are the source's (claude-acct room --source).
ladder_counts() {
  shared_read active-queue active_items | dispatch_store ladder-counts --harness "$1"
}

# provider_hold_why <source> -> why the source takes no start, rc 0, or nothing, rc 1: a run on it ended
# on a provider refusal (end_reason provider) and its window has not reset (provider_hold_scan). It holds
# route and the ladder floors only; a hand `start --harness` ignores it, like every room check. The
# 11-19 canary lane sent 8 runs into one spent 5h budget, each dying at its first message. The ledger
# read is the store op's (fleet/src/dispatch/ladder.rs); only its rc 1 is "no hold", so an op that
# fails (a build without it answers 64) holds the source instead of sending runs into a refusal.
provider_hold_why() {
  local rc=0
  dispatch_store provider-hold --ends "$PROVIDER_ENDS" -- "${1:-}" || rc=$?
  [ "$rc" != 1 ] || return 1
  [ "$rc" = 0 ] || echo "the provider-hold check of ${1:-} failed (exit $rc), so it takes no start"
}

# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing. It is open when:
#  - lanes.yaml has a trainee block (model-lane prints {} when it is off or malformed), so the off switch,
#    `candidates: []`, stops a direct run too, which lands with no review,
#  - its source is not held (provider_hold_why),
#  - its source has room (`claude-acct room --source`): the source's cap, computed in the sources file from
#    the provider's published limit, less every item live on it, canaries and other harnesses included,
#    so a trainee's slots are what the canaries leave (trainee-steady-queue P3); a source with no such cap
#    takes trainees while its pace and budget have room (no hand-set count, ar-8419),
#  - no route of its trainee models is refused (ladder_route_why),
#  - it holds fewer waiting diffs than the block's `max_waiting` (2 when unset), so a review that waits on
#    claude stops a harness only once that many of its diffs wait, never at its first.
ladder_open_why() {
  local h="$1" waiting max src hold why row rc
  jq -e '[.candidates[]?] | length > 0' <<<"${TRAINEE_CONF:-null}" >/dev/null 2>&1 ||
    { echo "lanes.yaml has no trainee: lane (model-lane trainee)"; return 1; }
  src=$(harness_source "$h")
  [ -n "$src" ] || { echo "$h has no source in $HARNESSES"; return 1; }
  hold=$(provider_hold_why "$src") && { echo "$h: $hold"; return 1; }
  row=$(claude-acct room --source "$src" --json 2>/dev/null); rc=$?
  why=$(jq -r 'if .room.ok | not then .room.why // empty else empty end' <<<"$row" 2>/dev/null) || why=''
  [ "$rc" = 0 ] && [ -z "$why" ] || { echo "$h: $src: ${why:-claude-acct room --source gave no answer}"; return 1; }
  why=$(ladder_route_why "$h") || { echo "$h: $why"; return 1; }
  waiting=$(ladder_counts "$h") || { echo "the queue is unreadable, so $h's ladder rows are unknown"; return 1; }
  max=$(jq -r '.max_waiting // 2' <<<"$TRAINEE_CONF")
  [ "$waiting" -lt "$max" ] || { echo "$h holds $waiting waiting diffs, its max_waiting in lanes.yaml"; return 1; }
}

# ladder_route_why <harness> -> the first refusal of a route among the harness's trainee models (lanes.yaml
# candidates), route_held_why's answer, the one gateway_launch and the canary top-up read, rc 1, or nothing.
# One refused route shuts the harness: route picks its model by the slug, so a row the floor promoted
# could draw the refused one and wait in the queue. Go's monthly limit refused every go route while
# trainee-pool read go open (ar-7867).
ladder_route_why() {
  local m src why
  src=$(harness_source "$1")
  while IFS= read -r m; do
    why=$(route_held_why "$1" "$m" "$src") && { echo "$why"; return 1; }
  done < <(jq -r --arg h "$1" '.candidates[]? | select(.harness == $h) | .model // empty' <<<"$TRAINEE_CONF" 2>/dev/null)
  return 0
}
