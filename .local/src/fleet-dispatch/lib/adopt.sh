# shellcheck shell=bash
# fleet-dispatch lib/adopt.sh: Hands a parked PR to fleet-dispatch's own-parked-pr and headless-land store ops (fleet src/dispatch/parked.rs, headless.rs) with what only this shell holds (the reap's PR prefetch, the start gate), and runs the probe that runs adopt-prs (adopt_due); adopt-prs and validate are native (fleet src/dispatch/adopt.rs, validate.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# REAP_PR_JOBS: the PR reads reap_prs runs at once. One at a time, about 0.7 s each, the reads of 53 parked
# PRs took 41 s of a 159 s reap sessions step on razer-laptop (2026-12-14, ar-9642).
REAP_PR_JOBS=8   # mechanism: enough reads at once to take a reap's PRs in seconds, few enough for one gh token

# reap_prs <queue list> -> "<ref>\t<PR_STATE line>" for each PR of each review item that names one (owner/repo#N, no
# merged:), each ref read once, REAP_PR_JOBS at a time; reap_once keeps them in PR_SNAP for settle_item and own_first_open
# alone (pr_snap_line). A read that fails or reads an open PR's mergeable UNKNOWN prints nothing, so its item reads live (ar-9893).
reap_prs() { dispatch_store pr-snap --jobs "$REAP_PR_JOBS" --fields "$PR_STATE_JSON" <<<"$1"; }

# pr_snap_line <ref> -> the reap's prefetched line for <ref> (reap_prs) when it reads OPEN or MERGED, rc 1 otherwise.
# A merge is final; a CLOSED PR is read live, since one reopened since would fail its item.
pr_snap_line() {
  [ -n "$1" ] && [[ "${PR_SNAP[$1]:-}" == OPEN\ * || "${PR_SNAP[$1]:-}" == MERGED\ * ]] || return 1
  printf '%s\n' "${PR_SNAP[$1]}"
}

# own_parked_pr <slug> <session> <item json> <head oid> <ci> [mergeable] [red runs] [red jobs] -- a review item whose
# session is gone gets an owner once its PR checks finish: fix-ci for a red PR, a headless agent-land then a lander for a
# green one, a lander for a conflict, then one ask (fleet src/dispatch/parked.rs says each rule). The store op gets what
# only this shell holds: the reap's prefetched PR line (pr_snap_line), dropped from PR_SNAP once read, and for a green PR
# its validate item (live_validate) and the headless start gate (land_gate).
own_parked_pr() {
  local pr out gate=() val=''
  pr=$(jq -r '.pr // ""' <<<"$3")
  if [ "$5" = PASS ] && [ "${6:-}" != CONFLICTING ]; then land_gate gate "$3"; val=$(live_validate "$1" "$3"); fi
  out=$(with_roster dispatch_store own-parked-pr --fields "$PR_STATE_JSON" --snap "$(pr_snap_line "$pr")" --validating "$val" "${gate[@]}" -- \
    "$1" "$2" "$4" "$5" "${6:-}" "${7:-}" "${8:-}" <<<"$3")
  [ -z "$pr" ] || unset 'PR_SNAP[$pr]'
  land_started "$1" "$out"
  [ -z "$out" ] || printf '%s\n' "$out"
}

# headless_land <slug> <item json> <pr> <head> -- a green parked PR landed by agent-land in the transient user service
# fleet-land-<slug>, no lander session (fleet src/dispatch/headless.rs); rc 1 when a lander session takes it. settle_item
# calls it for a handed-off item whose PR merged, <head> its merge commit.
headless_land() {
  local gate=() out rc=0
  land_gate gate "$2"
  out=$(dispatch_store headless-land "${gate[@]}" -- "$1" "$3" "$4" <<<"$2") || rc=$?
  land_started "$1" "$out"
  [ -z "$out" ] || printf '%s\n' "$out"
  return "$rc"
}

# land_gate <array name> <item json> -- the headless start's gate, into that array as --held <why> [--remote 1]: none
# under the dispatch hold or a runners hold (fleet_paused), or this machine's own load (machine_why: agent-land's
# overlay_gate runs bats here), where each live land unit counts as a session start does (LAND_STARTED, load.rs
# land_epochs). Under the load with a fleet worker open (remote_open) a lander placed there lands it now; the reap runs
# before pass_room's probe_hosts, so the workers are probed here, once a reap, only when the load holds.
land_gate() {
  local -n into=$1
  local why
  if why=$(land_held); then into=(--held "$why"); return 0; fi
  [ -n "$why" ] || return 0
  into=(--held "$why")
  [ -z "$(jq -r '.merged // ""' <<<"$2")" ] && { [ "${#HOST_PROBE[@]}" -gt 0 ] || probe_hosts; } && remote_open && into+=(--remote 1)
  return 0
}

# land_held -> why a headless start waits, empty for none: rc 0 for a hold (fleet_paused), 1 for this machine's own load
# (machine_why) or none. A merged PR has no lander to place on a worker, so reap_steps' queued-merged takes this alone.
land_held() { fleet_paused && return 0; machine_why; return 1; }

# land_started_lines <what a store op said> -- land_started for each item a line of it started headless.
land_started_lines() {
  local l
  while IFS= read -r l; do [[ "$l" =~ ^landing\ queue\ item\ ([^ ]+)\ headless\ \( ]] && land_started "${BASH_REMATCH[1]}" "$l"; done <<<"$1"
  return 0
}

# land_started <slug> <what the store op said> -- records a headless start in the pass's LAND_STARTED, which machine_why reads.
land_started() {
  [[ "$2" == *"landing queue item $1 headless ("* ]] && declare -p LAND_STARTED >/dev/null 2>&1 && LAND_STARTED[fleet-land-$1.service]=$EPOCHSECONDS
  return 0
}

# adopt_due -- a watch of ADOPT_WATCHES (agent-queue store adopt-watches, fleet src/queue/redclose.rs) reads TRIP and has probed since the last adoption ($DIR/adopt-prs).
# A session that ends without landing its PR emits nothing, so the watch's probe is the one signal, and
# one adoption a probe keeps this to the watch's cadence with no timer of its own. agent-land's recheck after it lands an
# adopted PR (its watch-gate store op) counts as a probe: a pass then adopts only PRs no item names yet.
adopt_due() {
  local w
  for w in $(agent-queue store adopt-watches); do [ "$(cat "$ADOPT_WATCH_DIR/$w.state" 2>/dev/null)" = TRIP ] && [ "$ADOPT_WATCH_DIR/$w.lastrun" -nt "$DIR/adopt-prs" ] && return 0; done; return 1
}

# pr_event <ledger> -> what the PR of a why=pr ledger (its pr=<owner>/<repo>#<N>) did, read from the PR store
# (schedules-sync prs): merged, closed (without a merge), red (open, every run on its head finished and one
# failed: --checks FAIL) or wait (open with checks pending, passing or none, or a store that cannot say, which
# the next pass reads again). The open list alone is asked for checks: --checks joins every listed PR's head.
pr_event() {
  local pr repo n st
  pr=$(sed -n '/^pr=/{s///p;q;}' "$1")
  [[ "$pr" =~ ^(.+)#([0-9]+)$ ]] || { echo wait; return 0; }
  repo=${BASH_REMATCH[1]} n=${BASH_REMATCH[2]}
  # bounded: a number, flag or timestamp
  st=$(schedules-sync prs "$repo" 2>/dev/null | jq -r --argjson n "$n" 'map(select(.number == $n)) | first | .state // empty' 2>/dev/null)
  case $st in
    MERGED) echo merged ;;
    CLOSED) echo closed ;;
    OPEN) st=$(schedules-sync prs "$repo" --state open --checks 2>/dev/null |
                 # bounded: a number, flag or timestamp
                 jq -r --argjson n "$n" 'map(select(.number == $n)) | first | .ci // empty' 2>/dev/null)
          if [ "$st" = FAIL ]; then echo red; else echo wait; fi ;;
    *) echo wait ;;
  esac
}

# unpark_pr_waits -- resume each session parked on its PR (ledger why=pr, claude-acct park --why pr), oldest
# park first, once pr_event reads its PR merged, closed or red, and at no other time; the resume prompt names
# the event (claude-acct unpark --event). Every other why is left alone: park,
# budget and human never this pass's. A dispatch hold holds it, and each resume takes one from the shared wake
# budget (agent-core wake), the rest waiting for a later pass; a failed resume is noted in PR_WAIT_FAILED and not
# retried for the same park and event. It runs in each pass and in
# each kick round (kick_start), which schedules-sync wakes on a PR's merge, close or red head (dispatch_wake).
unpark_pr_waits() {
  local ledgers f key ev pr out tried
  ledgers=$(parked_by pr)
  [ -n "$ledgers" ] || return 0
  ! stage_held dispatch >/dev/null || return 0
  while IFS=$'\t' read -r _ f; do
    key=${f##*/}
    ev=$(pr_event "$f")
    [ "$ev" != wait ] || continue
    pr=$(sed -n '/^pr=/{s///p;q;}' "$f")
    # A resume that failed on this park and event (its pane gone, a claude live in it) is tried again
    # only on a new event or a new park, so one stuck ledger spends no wake on every kick.
    tried="$key $(sed -n '/^parked=/{s///p;q;}' "$f") $ev"
    grep -qxF "$tried" "$PR_WAIT_FAILED" 2>/dev/null && continue
    if [ "$DRY" = 1 ]; then say "would unpark $key: PR $pr $ev"; continue; fi
    wake_take pr "$key" || { say "unpark $key (PR $pr $ev) $WAKE_REFUSED"; break; }
    if out=$(claude-acct unpark "$key" --event "$ev" 2>&1); then
      say "unparked $key: PR $pr $ev"
    else
      out=$(tail -n 1 <<<"$out"); say "unpark $key (PR $pr $ev) failed: $out"
      mkdir -p "$DIR" && echo "$tried" >> "$PR_WAIT_FAILED"
    fi
  done <<<"$ledgers"
  return 0
}

# own_first_open <slug> <session> <item json> [refs] [reading] -- an item parked on several PRs is owned on the first that reads
# OPEN, as any parked PR is: own_parked_pr gives it fix-ci on a red and a lander on a green or a conflict, then its one
# ask (ask_stuck). [refs] is the item's pr:; with none it is settle_partial's parked item, whose list is
# partial_waits_on's (agent-land --partial keeps the unmerged ones in pr:, and a landing that ended unmerged leaves its
# PR in open_pr:), and since own_parked_pr rewrites the note, partial_parked (that list, partial_owned) holds it parked.
# [reading] is settle_item's line for a one-PR item, never read again here: a prefetch of mergeable UNKNOWN made it a live
# read (reap_prs), and a second one costs a call and can differ. own_parked_pr and what it calls read one PR from pr:,
# so it gets a view with pr: set to that ref (later_prs: the refs after it, unread, so headless_land leaves a landing
# agent-land would refuse while one is open to a lander), and the stored item records a ref other than its pr: as own_pr,
# which the fix-ci and land briefs read. A pending PR waits for its checks.
# An unreadable ref is skipped. Fails (1) when none reads OPEN, for settle_partial's park note and row.
own_first_open() {
  local refs=${4:-} ref view info=${5:-} state='' oid head ci mergeable reruns redjobs
  [ -n "$refs" ] || refs=$(partial_waits_on "$3") || return 1
  for ref in $refs; do
    view=$(jq -c --arg r "$ref" --arg l "${refs##*"$ref"}" '.pr = $r | .later_prs = $l' <<<"$3")
    { [ "$refs" = "$ref" ] && [ -n "$info" ]; } || info=$(pr_snap_line "$ref" || item_pr_state "$1" "$view") || continue
    read -r state oid head ci mergeable reruns redjobs <<<"$info"
    [ "$state" != OPEN ] || break
  done
  [ "$state" = OPEN ] || return 1
  reap_unstuck "$1"
  [ -n "${4:-}" ] || partial_owned "$3" || agent-queue set "$1" "partial_parked=$refs" >/dev/null || return 0
  [ "$(jq -r '.own_pr // .pr // ""' <<<"$3")" = "$ref" ] || agent-queue set "$1" "own_pr=$ref" >/dev/null || return 0
  own_parked_pr "$1" "$2" "$view" "${head#-}" "$ci" "$mergeable" "$reruns" "$redjobs" || :
}

# partial_validate_held <slug> <session> <item json> <state> <merged> -- settle_partial's wait on a live validate
# item (agent-land validate gate), whose session makes the final landing: a requeue starts a session with nothing
# to do, and a second end files a stuck row (ar-5237, ar-5334). Succeeds when the item waits on it (moved to review
# once). With the rest of its PRs merged (<merged>, partial_rest_merged's), a verdict has nothing left to merge and the
# validate item, held on the author by its after:, never starts: it is cancelled as moot and this fails, so the
# unpark runs; a refused cancel goes to reap_stuck's ask. Why: ar-8975 sat in review from 2026-12-15 on
# validate-ar-8975-94ecfb67 after .dotfiles#5618 merged (ar-10202). Reads settle_item's st through <state>.
partial_validate_held() {
  local v; v=$(live_validate "$1" "$3")
  [ -n "$v" ] || return 1
  if [ -n "$5" ]; then
    if agent-queue drop "$v" --as moot --why "its author $1's PR $5 merged without its verdict" >/dev/null 2>&1; then
      logline "reaped $2: cancelled validate item $v: $5 merged without its verdict"; return 1
    fi
    reap_stuck "$1" "$3" "reaped $2: queue item $1 left: its validate item $v, moot since $5 merged, did not cancel" \
      "chore(land): validate item $v of a partial whose rest merged ($5) will not drop, so the partial stays parked; drop it or close the partial"
    return 0
  fi
  [ "$4" != review ] || return 0
  reap_move "$1" review --if "$4" >/dev/null || return 0
  note_add "$1" "$3" "session $2 ended; $v lands its final landing"
  logline "reaped $2: queue item $1 in review: $v lands its final landing"
}

# partial_owned <item json> -- own_parked_pr owns this partial's open PR: partial_parked names the PRs it parked on
# (partial_waits_on; an older stamp of the raw pr: also counts).
partial_owned() { dispatch_store partial-owned <<<"$1"; }

# pr_owner_drop <slug> <item json> [<field>= ...] -- drop what own_parked_pr stamped on an item whose PR merged, and any
# field given: item_brief reads pr_owner with its tries first, so its next run would be briefed to fix or land a
# merged PR (the land brief: "in conflict at <head>") instead of its rest. pr_owner: human (a `legal-pr` or `auth-pr`
# item's) stays. Returns agent-queue set's status, for the caller to log or ignore. settle_partial, before it requeues
# a parked partial for its final landing, also drops its park (partial_parked= own_pr=).
pr_owner_drop() { dispatch_store pr-owner-drop -- "$1" "${@:3}" <<<"$2"; }

# partial_waits_on <item json> -> the PRs a parked partial's final landing waits on, space-joined: those its
# pr: and open_pr: name that landed_by does not (agent-land records each landing there). partial_rest_merged
# reads when they have merged, own_first_open and partial_owned read which one is open, and the file locks free a
# parked partial with none left, all from the one list (partial_rest, fleet src/dispatch/locks.rs). Fails when there are none.
partial_waits_on() { dispatch_store partial-waits <<<"$1"; }

# partial_left <item json> -> partial_waits_on's refs that the PRs a partial has merged leave out, the part still to land
# (fleet src/dispatch/brief.rs).
partial_left() { dispatch_store partial-left <<<"$1"; }

# partial_said <item json> [rest] -> "<landed> merged as a partial" for reap's notes, rows and asks; with rest, the PRs still to land.
partial_said() { dispatch_store partial-said -- ${2:+"$2"} <<<"$1"; }

# partial_rest_merged <item json> <since> -> the PRs the final landing waits on, once every one has merged after <since> (the
# review: stamp of its park); fails otherwise (fleet src/dispatch/partial.rs).
partial_rest_merged() { dispatch_store partial-rest-merged --since "$2" <<<"$1"; }

# partial_void <slug> <session> -- settle_item's partial whose rest is void (every PR closed with no change left, partial.rs rest_void) is no partial: those refs
# leave pr: and open_pr:, partial: clears, and settle_item goes on with the PRs left, which landed, so it closes on
# them; merged: goes, as agent-queue set drops it on a new pr:, and settle_item reads the merge again. Rewrites
# settle_item's it to match the item. Fails, the item untouched, when the
# rest is not void, no PR is left, or the item cannot be rewritten.
partial_void() {
  local void pr open
  void=$(dispatch_store partial-rest-void <<<"$it") || return 1
  IFS=$'\x1f' read -r pr open < <(jq -r --arg v " ${void,,} " 'def keep: [split(" ")[] | select(. != "") | . as $r
    | select($v | contains(" " + ($r | ascii_downcase) + " ") | not)] | join(" ");
    [(.pr // "" | keep), (.open_pr // "" | keep)] | join("\u001f")' <<<"$it")
  [ -n "$pr" ] && AQ_PR_PROVEN=1 agent-queue set "$1" "pr=$pr" "open_pr=$open" partial= >/dev/null || return 1
  it=$(jq -c --arg p "$pr" --arg o "$open" '.pr = $p | .open_pr = $o | .partial = "" | del(.merged)' <<<"$it")
  note_add "$1" "$it" "session $2 ended; $void closed with no change left to land, so it settles on $pr"
  logline "reaped $2: queue item $1: its partial rest $void closed with no change left to land; it settles on $pr"
}
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8103 (P29) | system: dispatch
