# shellcheck shell=bash
# fleet-dispatch lib/adopt.sh: runs the probe that runs adopt-prs (adopt_due) and unparks a session parked on a PR event (pr_event, unpark_pr_waits); adopt-prs and validate are native (fleet src/dispatch/adopt.rs, validate.rs), and the reap owns a parked PR natively (parked.rs, headless.rs, settle_tree.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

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
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8103 (P29) | system: dispatch
