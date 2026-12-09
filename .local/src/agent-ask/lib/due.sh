# shellcheck shell=bash
# agent-ask lib/due.sh: Time-driven asks: live answers that land after a delay, rejudging timed-out ones (sweep, assume-due), and park, unpark, expire and recommend.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# drop_arm <file>: the ask is not armed any more, and keeps no answer to assume.
drop_arm() { drop_field "$1" assume_at assume_answer "${@:2}"; }

# delay_rows: the live cells as `<type> <level> <minutes>`, one per line; the one reader of
# DELAY_RULES (space or comma separated). A hard stop (JUDGE_HARD_STOPS), a row that is not
# `<type>@<level>=<minutes>`, a level that is none of JUDGE_LEVELS and a second row for one type that does not reach a higher level than its
# first are refused, never read as 0, and a demoted cell (`<type>@<level>` in the demote list)
# is left out. A type may carry one row per level band, lowest first: `t@repo=0 t@fleet=240`
# answers self and repo at post and waits 240 minutes at fleet, so a wider reach waits longer.
delay_rows() {
  local row type level wait demoted l i top rank
  local -A ceil=()
  demoted=" $(cut -f1 "$AGENT_ASK_DEMOTED" 2>/dev/null | tr '\n' ' ') "
  for row in $(tr ',' ' ' <<<"$(judge_conf DELAY_RULES "")"); do
    type="${row%%[@=]*}"
    case " $JUDGE_HARD_STOPS " in
      *" $type "*) echo "agent-ask: DELAY_RULES refuses $type: a hard stop is the human's" >&2; continue ;;
    esac
    [[ "$row" =~ ^[^=@]+@([a-z]+)=([0-9]+)$ ]] ||
      { echo "agent-ask: DELAY_RULES refuses '$row': a row is <type>@<level>=<minutes>" >&2; continue; }
    level="${BASH_REMATCH[1]}"; wait="${BASH_REMATCH[2]}"
    case " $JUDGE_LEVELS " in
      *" $level "*) ;;
      *) echo "agent-ask: DELAY_RULES refuses '$row': the judge answers at $JUDGE_LEVELS, never $level" >&2; continue ;;
    esac
    rank=0; i=0
    for l in $JUDGE_LEVELS; do i=$((i + 1)); [ "$l" = "$level" ] && rank=$i; done
    [ "$rank" -gt "${ceil[$type]:-0}" ] ||
      { echo "agent-ask: DELAY_RULES refuses '$row': $type has a row at $level or above already (rows for one type go up the levels)" >&2; continue; }
    top="${ceil[$type]:-0}"; ceil[$type]="$rank"; i=0
    for l in $JUDGE_LEVELS; do
      i=$((i + 1))
      [ "$i" -le "$top" ] && continue
      case "$demoted" in *" $type@$l "*) ;; *) printf '%s %s %d\n' "$type" "$l" "$((10#$wait))" ;; esac
      [ "$l" = "$level" ] && break
    done
  done
}

# live_rules: the cells the judge answers now, `<type>@<level>`, one per line.
live_rules() { delay_rows | awk '{ print $1 "@" $2 }'; }

# delay_of <rule> <level>: the minutes that type waits at that level; fails when the judge does
# not answer it there, an ask with no level included.
# awk reads every row: an early exit would SIGPIPE delay_rows, and pipefail would fail the lookup.
delay_of() { delay_rows | awk -v r="$1" -v l="$2" '$1 == r && $2 == l && !found { print $3; found = 1 } END { exit !found }'; }

# live_answer <file>: print the answer the judge gives this ask when its rule is live. Fails on
# anything else: an approval, a human-only ask, a human or error call, a shadow rule. The one
# place that decides; a gate is answered like a question, under its cell's level ceiling.
live_answer() {
  local f="$1" judge rule ans
  [ "$(field "$f" kind)" != approval ] || return 1
  [ "$(field "$f" judge_human_only)" != true ] || return 1
  judge="$(field "$f" judge)"; rule="$(field "$f" judge_rule)"
  case "$judge" in
    take-recommend) ans="$(field "$f" recommend)" ;;
    answer:*) ans="${judge#answer:}" ;;
    *) return 1 ;;
  esac
  [ -n "$ans" ] && [ -n "$rule" ] && delay_of "$rule" "$(field "$f" judge_level)" >/dev/null || return 1
  printf '%s\n' "$ans"
}

# live_due <file> <answer>: whether a live answer goes out now. A wait of 0 does. Any other wait
# arms the ask and says no: `assume_answer`, then `assume_at`, the deadline. The same answer keeps
# its clock, a different one starts a full window. `assume_at` stays on a fired ask as its record.
live_due() {
  local f="$1" ans="$2" wait
  wait="$(delay_of "$(field "$f" judge_rule)" "$(field "$f" judge_level)" 2>/dev/null)"
  [ "${wait:-0}" -gt 0 ] || return 0
  [ -n "$(field "$f" assume_at)" ] && [ "$(field "$f" assume_answer)" = "$ans" ] && return 1
  fm_set "$f" assume_answer "$ans" assume_at "$(now_iso "+$wait minutes")"
  queue_changed
  return 1
}

# judge_said <file> <answer>: the line that tells a session the judge answered and why.
judge_said() {
  local reason; reason="$(field "$1" judge_reason)"
  printf 'Answered by the judge (%s): %s - %s. Proceed; the human can override in this session.' \
    "$(field "$1" judge_rule)" "$2" "${reason%.}"
}

# answer_live <file>: at post, answer the ask as its judge said when its rule is live and its wait
# is 0. The asker is the one reading this, so the answer goes to its stderr, not typed into its
# pane or filed.
answer_live() {
  local f="$1" ans
  ans="$(live_answer "$f")" && live_due "$f" "$ans" && record_answer "$f" judge "$ans" || return 1
  told_at_post "$f" "$(judge_said "$f" "$ans")"
}

# told_at_post <file> <line>: an ask answered live at its own post: the asker reads
# <line> on stderr, and the answer goes to any other session waiting on it, then to its resume.
told_at_post() {
  local f="$1"
  printf '%s\n' "$2" >&2
  # A session that joined the blocker ask during the judge's call reads the answer from no stderr:
  # it goes out through delivery, past the asker, who has it here. No session attaches once it is
  # answered (attach_session), so the count read now is final.
  if [ "$(ask_sessions "$f" | wc -l)" -gt 1 ]; then
    fm_set "$f" delivery queued delivery_at "$(now_iso)" delivery_skip "$(field "$f" claude_session)"
    delivery_changed
  fi
  # An asker with a session is reading this line now, so it carries on; a script with none has its resume.
  local who=""
  [ -z "$(field "$f" claude_session)" ] || who="the asking session"
  start_resume "$(field "$f" id)" "$who"
}

# judge_guarded <file> <reason>: judge the ask behind AGENT_ASK_JUDGE_TIMEOUT. A call the guard
# verdict goes first, since cmd_judge keeps `judge` until it writes the next one; a switched-off judge
# keeps it (cmd_judge returns before it drops anything).
# keeps it (cmd_judge puts it back after the refused call).
judge_guarded() {
  rm -f -- "$1.first"
  ask_runner_off ask-judge || drop_field "$1" judge judge_reason judged_at
  local rc=0
  timeout --kill-after="$JUDGE_KILL_WAIT" "$AGENT_ASK_JUDGE_TIMEOUT" "$ASK_SELF" judge "$(field "$1" id)" >/dev/null 2>&1 < /dev/null || rc=$?
  case $rc in
    124|137)
      # A guard that ends the second human_fact call (cmd_judge) puts the first verdict back.
      if [ -f "$1.first" ] && [ "$(field "$1" status)" = pending ]; then verdict_restore "$1"
      else [ -n "$(field "$1" judge)" ] || judge_record "$1" error "" "$2" ""; fi ;;
  esac
  rm -f -- "$1.first"
  return "$rc"
}

verdict_save() {
  local k v
  for k in $VERDICT_KEYS; do v="$(field "$1" "$k")"; [ -z "$v" ] || printf '%s\t%s\n' "$k" "$v"; done > "$1.first"
}

verdict_restore() {
  local k v kv=()
  while IFS=$'\t' read -r k v; do kv+=("$k" "$v"); done < "$1.first"
  # shellcheck disable=SC2086 # a word list
  drop_field "$1" $VERDICT_KEYS
  [ "${#kv[@]}" -eq 0 ] || fm_set "$1" "${kv[@]}"
  queue_changed
}

timed_out_reason() { printf '%s%ss%s' "$TIMED_OUT" "$AGENT_ASK_JUDGE_TIMEOUT" "${1:+$AGAIN}"; }

# rejudge <file> [guard reason]: judge the pending ask again (behind the guard when a reason is
# given) and act on the verdict: joined to an older ask, else a live answer through
# cmd_answer's delivery (typed into a live session, else a board row, then resume), or armed when
# its type waits; an action ask post left with the human is routed to a sheet row (reroute_action).
# Prints the settle, `routed`, `answered <x>`, `armed <x>`, or `yours`.
rejudge() {
  local f="$1" id ans settled said=yours rc=0
  id="$(field "$f" id)"
  if [ -n "${2:-}" ]; then judge_guarded "$f" "$2" || rc=$?
  else "$ASK_SELF" judge "$id" >/dev/null 2>&1 < /dev/null || rc=$?; fi
  # A judge that did not run (its budget, or switched off: EX_OFF) acts on no verdict, not even a kept one.
  if [ "$rc" = "$EX_BUDGET" ]; then printf '%s\n' "$said"; return 0; fi
  if settled="$(settle_by_verdict "$f")"; then
    said="$settled"
  elif reroute_action "$f"; then
    said=routed
  elif ans="$(live_answer "$f")"; then
    if ! live_due "$f" "$ans"; then said="armed $ans"
    elif cmd_answer --by judge "$id" "$ans" 2>/dev/null; then said="answered $ans"; fi
  fi
  printf '%s\n' "$said"
}

# rejudge_missed: judge once more one pending ask a pass that has no verdict to stand on: one whose
# judge call post's guard ended (a second timeout is not tried again), and one never judged, because its
# call met the judge's budget or the judge was off at post. Nothing else judged one again but a hand-run
# sweep, so it stayed the human's: 12 timed-out asks from 2026-11-05 to 11-23 (ar-2553), and 2cNU0i and
# YGMLab read "not judged" for 18h (2026-12-07). One ask a pass: each call can take the guard plus its
# kill wait, inside agent-ask-due.service's TimeoutStartSec, and fleet-state.service starts it every minute.
# The ask least recently written goes first, and one its call leaves unjudged is touched to the back, so
# one never holds the rest. One with no verdict written inside the guard plus its kill wait is skipped:
# its post's own judge call may still run, and two calls on one ask race. A timed-out one's call is over.
rejudge_missed() {
  local f m why ripe
  # A switched-off judge keeps the verdict it has, so the first such ask would be picked every pass.
  ! ask_runner_off ask-judge || return 0
  ripe=$(($(date +%s) - AGENT_ASK_JUDGE_TIMEOUT - JUDGE_KILL_WAIT))
  while IFS=' ' read -r m f; do
    is_parked "$f" && continue
    why="$(field "$f" judge_reason)"
    if [ -z "$(field "$f" judge)" ]; then
      ((m < ripe)) || continue
      why="$(timed_out_reason)"
    elif [[ "$why" == "$TIMED_OUT"* && "$why" != *"$AGAIN" ]]; then why="$(timed_out_reason again)"
    else continue; fi
    rejudge "$f" "$why" >/dev/null
    # Still no verdict (a budget stop, a judge that wrote none): the back of the line next pass.
    [ -n "$(field "$f" judge)" ] || touch -- "$f"
    return 0
  done < <(ask_files --all | ask_open_files | xargs -r -d '\n' awk '
    FNR == 1 { if (p != "" && !s) print p; p = FILENAME; s = 0 }
    /^judge: / && $0 != "judge: error" { s = 1; nextfile }
    END { if (p != "" && !s) print p }' | xargs -r -d '\n' stat -c '%Y %n' | sort -n)
}

# cmd_sweep [project|--all]: judge every pending ask again and answer or arm the live ones (rejudge).
cmd_sweep() {
  local scope="${1:---all}" f id said
  load_queue_asks
  while IFS= read -r f; do
    [ "$(field "$f" status)" = pending ] || continue
    id="$(field "$f" id)"
    if check_settle "$f" 2>/dev/null; then
      printf '%s\t%s\t%s\t%s\t%s\n' "$(field "$f" project)" "$id" "answered check" check "$(field "$f" judge_reason)"
      continue
    fi
    is_parked "$f" && continue
    said="$(rejudge "$f")"
    printf '%s\t%s\t%s\t%s\t%s\n' "$(field "$f" project)" "$id" "$said" "$(field "$f" judge_rule)" "$(field "$f" judge_reason)"
  done < <(ask_files "$scope" | sort)
}

# settle_released: answer each routed ask whose hold is gone, as its release does (agent-hold
# release calls agent-ask released). A failed call, or a hold file removed by hand, would leave the
# ask cancelled and its resume never run. Only an ask the hold carried (a resume or a blocker,
# route_physical), and only once agent-hold reads the hold free (cmd_released); record_answer makes
# it once, so a release racing this pass answers it one time.
settle_released() {
  local f
  while IFS= read -r f; do
    is_routed "$f" && [ -n "$(field "$f" resume)$(field "$f" blocker)" ] || continue
    cmd_released "$(field "$f" id)" "$(field "$f" routed_hold)" 2>/dev/null || continue
    echo "agent-ask: $(field "$f" id) answered done: its hold $(field "$f" routed_hold) is gone" >&2
  done < <(ask_files --all | xargs -r -d '\n' grep -l '^routed_hold: .' 2>/dev/null)
}

# cmd_assume_due: fire every armed ask whose wait has passed. The verdict is read again first, and
# anything that moved it inside the window (an error, a demote, a row gone, a new recommendation)
# drops the arm: the human keeps the ask, and only a hand-run sweep arms it again. A session in a
# dialog stays armed for the next pass, because deliver_to_session would drop the answer unseen.
cmd_assume_due() {
  local f ans due now floor row rc; now="$(date +%s)"
  load_queue_asks
  while IFS= read -r f; do check_settle "$f" || true
  done < <(ask_files --all | xargs -r -d '\n' grep -l '^check: .' 2>/dev/null |
    ask_open_files)
  while IFS= read -r f; do
    load_ask "$f"
    due="$(date -d "${ASK[assume_at]}" +%s 2>/dev/null)" && [ "$due" -le "$now" ] || continue
    if ! ans="$(live_answer "$f")" || [ "$ans" != "${ASK[assume_answer]:-}" ]; then
      drop_arm "$f"; queue_changed
      echo "agent-ask: ${ASK[id]} not assumed: its verdict moved inside the window, so it stays with the human" >&2
      continue
    fi
    # An arm whose answer could take the human's work off the queue (human_cancel) is theirs: the
    # next judge pass holds it for them, so it never fires in between.
    if floor="$(human_cancel "$f" "$ans")"; then
      drop_arm "$f"; queue_changed
      echo "agent-ask: ${ASK[id]} not assumed: it could take $floor off the queue, work the human asked for, so it stays with the human" >&2
      continue
    fi
    # A session the panel could not show may sit in a dialog: the assumption waits for a read that works.
    rc=0; row="$(live_row "${ASK[claude_session]:-}")" || rc=$?
    [ "$rc" -ne 2 ] || { echo "agent-ask: ${ASK[id]} not assumed yet: agent-panel list failed, so its session is unseen and may sit in a dialog" >&2; continue; }
    in_dialog "$row" && continue
    cmd_answer --by judge "${ASK[id]}" "$ans"
  done < <(ask_files --all | xargs -r -d '\n' grep -l '^assume_at: .' 2>/dev/null |
    ask_open_files)
  settle_released
  cmd_expire
  standing_pass
  # Last, so a stalled call never holds expiry.
  rejudge_missed
}

# judge_demote_check <file>: after an override on this live answer, take its cell (its type at
# its level, `<type>@<level>`) out of the live set when precision over the cell's last
# AGENT_ASK_LIVE_BAR live answers is under AGENT_ASK_DEMOTE_PRECISION, once there are
# AGENT_ASK_DEMOTE_MIN of them. A window, not a lifetime count, so one early miss does not end a
# cell that is right 9 times in 10. A cell, not a type, so misses where a wrong answer reaches
# far do not end the answers where it reaches least. A human answer inside a wait counts when it
# was reviewed, agreeing or not, so the window is not all misses; the review runs before that
# answer is written, hence the fallback to the override's time. Pages once and files one board row.
judge_demote_check() {
  local f="$1" rule level id n over
  rule="$(field "$f" judge_rule)"; level="$(field "$f" judge_level)"; id="$(field "$f" id)"
  [ -n "$rule" ] && delay_of "$rule" "$level" >/dev/null || return 0
  # The cell's reviewed live answers (kept or overridden; silence is not a review, as in
  # judge-eval) as "<answered_at> <0|1 overridden>", newest last, then the window.
  read -r n over < <(ask_files --all | xargs -r -d "\n" awk -v rule="$rule" -v level="$level" '
    function out() {
      if (when == "") when = oat
      if (so == "" && ov != "" && ov != "none" && r == rule && lv == level && when != "") print when, (ov != "kept")
    }
    FNR == 1 { if (NR > 1) out(); by = r = lv = when = ov = oat = so = "" }
    /^standing_order: / && so == "" { so = 1 }
    /^answered_by: / && by == "" { by = substr($0, 14) }
    /^judge_rule: / && r == "" { r = substr($0, 13) }
    /^judge_level: / && lv == "" { lv = substr($0, 14) }
    /^answered_at: / && when == "" { when = substr($0, 14) }
    /^judge_override: / && ov == "" { ov = substr($0, 17) }
    /^judge_override_at: / && oat == "" { oat = substr($0, 20) }
    END { out() }' 2>/dev/null | sort | tail -n "$AGENT_ASK_LIVE_BAR" | awk '{ n++; o += $2 } END { print n + 0, o + 0 }')
  [ "${n:-0}" -ge "$AGENT_ASK_DEMOTE_MIN" ] || return 0
  [ $(( (n - over) * 100 )) -lt $(( n * AGENT_ASK_DEMOTE_PRECISION )) ] || return 0
  local cell="$rule@$level" why="$over of its last $n live answers overridden, under ${AGENT_ASK_DEMOTE_PRECISION}%"
  mkdir -p "$(dirname "$AGENT_ASK_DEMOTED")" 2>/dev/null
  printf '%s\t%s\t%s\n' "$cell" "$(now_iso)" "override on ask $id: $why" >> "$AGENT_ASK_DEMOTED"
  agent-notify -p high -t 'Judge demoted' \
    "The ask judge no longer answers $rule asks at level $level: $why. A board row says how to undo it." >/dev/null 2>&1 || true
  notes ptask "$AGENT_ASK_JUDGE_BOARD" --agent add \
    "check(judge): ask-judge $cell went back to shadow after the override on ask $id ($why); re-promote by deleting its line in $AGENT_ASK_DEMOTED, or lower or drop the $rule row in DELAY_RULES in ask-judge.conf by PR #size/s" \
    --origin agent-ask >/dev/null 2>&1 || true
}

# park_conf <KEY> <default>: one value of park.conf, else the default.
park_conf() {
  ( [ -r "$AGENT_ASK_PARK_CONF" ] && . "$AGENT_ASK_PARK_CONF" >/dev/null 2>&1; printf '%s' "${!1:-$2}" )
}

# park_days <priority>: the days park.conf's PARK_DAYS gives that priority, else its `normal` entry, else 7.
park_days() {
  local kv; declare -A d=()
  for kv in $(park_conf PARK_DAYS ""); do d[${kv%%=*}]=${kv#*=}; done
  echo "${d[${1:-normal}]:-${d[normal]:-7}}"
}

# ask_priority <file>: the priority of the queue item the ask holds, else of its `task:` item,
# else normal.
ask_priority() {
  local slug p=""
  slug="$(queue_holders "$(field "$1" id)" | awk 'NR==1' | cut -f1)"
  [ -n "$slug" ] || slug="$(field "$1" task)"
  [ -n "$slug" ] && p="$($AGENT_ASK_QUEUE_CMD show "$slug" --json 2>/dev/null | jq -r '.priority // empty' 2>/dev/null)"
  echo "${p:-normal}"
}

cmd_park() {
  local id="" until="" f at days
  while [ $# -gt 0 ]; do
    case "$1" in
      --until) [ $# -ge 2 ] && [ -n "$2" ] || { echo "agent-ask park: --until needs a date" >&2; return 2; }
        until="$2"; shift 2 ;;
      *) id="$1"; shift ;;
    esac
  done
  [ -n "$id" ] || { echo "usage: agent-ask park <id> [--until <date>]" >&2; return 2; }
  f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  [ "$(field "$f" status)" = pending ] || { echo "agent-ask: $id is $(field "$f" status); only a pending ask parks" >&2; return 1; }
  if [ -n "$until" ]; then
    at="$(now_utc "$until" 2>/dev/null)" || { echo "agent-ask park: '$until' is not a date" >&2; return 2; }
    [[ "$at" > "$(now_utc)" ]] || { echo "agent-ask park: $until is not in the future" >&2; return 2; }
  else
    days="$(park_days "$(ask_priority "$f")")"
    [[ "$days" =~ ^[0-9]+$ ]] && [ "$days" -gt 0 ] || { echo "agent-ask park: PARK_DAYS gives '$days', not a whole number of days ($AGENT_ASK_PARK_CONF)" >&2; return 2; }
    at="$(now_utc "+$days days")"
  fi
  # A parked ask is out of the judge's way too: an arm would answer it while the human is away.
  # A park by hand is the human's own, so it drops expire's idle mark (cmd_expire).
  drop_arm "$f" parked_by
  fm_set "$f" parked_until "$at" parked_at "$(now_iso)"
  queue_changed
  echo "parked $id until $(date -d "$at" '+%a %b %-d %H:%M')" >&2
}

cmd_unpark() {
  local id="${1:-}" f
  [ -n "$id" ] || { echo "usage: agent-ask unpark <id>" >&2; return 2; }
  f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  drop_field "$f" parked_until parked_at parked_by
  queue_changed
  echo "unparked $id" >&2
}

# cmd_expire [--dry-run]: close what no one will answer, with no model: each fleet-state pass, from
# assume-due. One line per ask it acts on, `<project> <id> <action> <reason>`, tab-separated; with
# --dry-run it only prints them. 2026-11-19: a hand review of 44 open asks found 25 needing no human.
#   - An ask whose question names a board row (row_named) the human answered an ask on after it was
#     posted is cancelled as a duplicate of that answer, however each is worded, when no live
#     session waits on it. 2026-11-22: hc-820 had three asks pending, worded three ways, and the
#     judge's same-question join never reads an approval or an audit, which all three were.
#   - An audit whose question names a board row whose queue item landed (row_landed) after it was
#     posted is cancelled as moot, with the same guards. 2026-11-23: audit 9sW8iy of a retry of
#     tr-186 stayed pending after tr-186 landed, since the judge's settled_by never reads an audit.
#     Audits only: a question or approval filed before a landing (deploy it?) is about what comes next.
#   - An ask that says today or tonight is cancelled once that day has ended and park.conf's
#     DATED_HOURS have passed since it was posted (96uJW2 asked for Steam keys for a playtest
#     and was still pending two days on), unless a live session waits on it or it has a resume
#     command of its own.
#   Neither touches an ask a queue item waits on (a cancel would leave the item held for good).
#   - An audit (`audit_of:`) unreviewed after park.conf's AUDIT_HOURS is cancelled. It labels a
#     judge answer the asker already acted on, and only a human review scores, so it ends as silence.
#   - An ask past IDLE_DAYS that no live session and no queue item waits on is parked for its
#     PARK_DAYS, marked `parked_by: idle`. Back from that park and still idle, it is cancelled. The
#     file stays (cancelled, with its reason), so nothing is copied to a board row; a hand park or
#     unpark drops the mark, so the human's own park always gets one more full round.
# A parked ask, audit or not, is left until it is back. An ask with a check is left to check_settle,
# and one with a resume command of its own is never idle: the answer starts work.
cmd_expire() {
  local dry=0; [ "${1:-}" = --dry-run ] && dry=1
  local audit_h idle_d dated_h now f id born age act why sid live free row landed dated
  audit_h="$(park_conf AUDIT_HOURS 24)"; idle_d="$(park_conf IDLE_DAYS 3)"; dated_h="$(park_conf DATED_HOURS 12)"
  [[ "$audit_h" =~ ^[1-9][0-9]*$ && "$idle_d" =~ ^[1-9][0-9]*$ && "$dated_h" =~ ^(0|[1-9][0-9]*)$ ]] ||
    { echo "agent-ask expire: AUDIT_HOURS, IDLE_DAYS and DATED_HOURS are whole numbers ($AGENT_ASK_PARK_CONF)" >&2; return 2; }
  now="$(date +%s)"
  load_queue_asks
  load_row_answers
  declare -gA ROW_LANDED=()
  while IFS= read -r f; do
    load_ask "$f"
    [ "${ASK[status]:-}" = pending ] || continue
    born="$(date -d "${ASK[created]:-}" +%s 2>/dev/null)" || continue
    age=$((now - born)); id="${ASK[id]:-}"
    ! is_parked "$f" || continue
    # free: no queue item waits on it, read from a queue that answered; an ask with a check is check_settle's.
    free=""; [ -n "${QUEUE_READ:-}" ] && ! queue_waits "$id" && [ -z "${ASK[check]:-}" ] && free=1
    # row: the board row a human answer has settled since this ask was posted. dated: its today or
    # tonight is over. Either closes it only when no live session waits on it; a dated ask with a
    # resume command of its own is work the answer starts, so it stays for the idle park.
    row="" landed="" dated=""
    if [ -n "$free" ] && row_named "${ASK[question]:-}" && [ "${ROW_ANS_AT[$ROW_NAMED]:-0}" -gt "$born" ]; then
      row="$ROW_NAMED"
    elif [ -n "$free" ] && [ -n "${ASK[audit_of]:-}" ] && [ -n "$ROW_NAMED" ] && row_landed "$ROW_NAMED" "$born"; then
      landed="$ROW_NAMED"
    elif [ -n "$free" ] && { [ -z "${ASK[resume]:-}" ] || [ "${ASK[resume]}" = "$REOPEN_RESUME" ]; } &&
      dated_due "${ASK[question]:-}" "$born" "$dated_h" && [ "$now" -ge "$DATED_DUE" ]; then
      dated=1
    fi
    if [ -n "$row$landed$dated" ]; then
      while IFS= read -r sid; do session_alive "$sid" && { row="" landed="" dated=""; break; }; done < <(ask_sessions "$f")
    fi
    if [ -n "$row" ]; then
      act=cancel why="duplicate of ${ROW_ANS_ID[$row]}: the human answered \"${ROW_ANS_SAID[$row]}\" on row $row after this was asked"
    elif [ -n "$landed" ]; then
      act=cancel why="moot: row $landed landed${ROW_LANDED_PR:+ ($ROW_LANDED_PR)} after this was asked"
    elif [ -n "$dated" ]; then
      act=cancel why="expired: it asked about $DATED_WORD on $(date -d "@$born" +%F), which has passed"
    elif [ -n "${ASK[audit_of]:-}" ]; then
      [ "$age" -ge $((audit_h * 3600)) ] || continue
      act=cancel why="expired: an audit unreviewed after ${audit_h}h scores as silence"
    else
      [ "$age" -ge $((idle_d * 86400)) ] || continue
      # A resume command of its own is work the answer starts, whether or not a session waits.
      [ -z "${ASK[resume]:-}" ] || [ "${ASK[resume]}" = "$REOPEN_RESUME" ] || continue
      [ -n "$free" ] || continue
      live=""
      while IFS= read -r sid; do session_alive "$sid" && { live=1; break; }; done < <(ask_sessions "$f")
      [ -z "$live" ] || continue
      if [ "${ASK[parked_by]:-}" = idle ]; then
        act=cancel why="closed: unanswered $((age / 86400))d with no session waiting; post again only when a later step changes the question"
      else
        act=park why="idle $((age / 86400))d with no session waiting"
      fi
    fi
    printf '%s\t%s\t%s\t%s\n' "${ASK[project]:-}" "$id" "$act" "$why"
    [ "$dry" = 0 ] || continue
    if [ "$act" = park ]; then
      cmd_park "$id" 2>/dev/null && fm_set "$f" parked_by idle
    else
      close_ask cancelled "$id" "$why" 2>/dev/null
    fi
  done < <(ask_files --all | ask_open_files | sort)
}

# row_named <text>: whether the text names exactly one board row id, `<code>-<n>` with a tracker
# code from project-map.json (project_codes, read once into ROW_CODES), as a whole word. Sets
# ROW_NAMED, so a loop over every answered ask forks nothing. None, or two different rows, fails.
row_named() {
  ROW_NAMED=""
  [ -n "${ROW_CODES+set}" ] || ROW_CODES="$(project_codes 2>/dev/null)"
  [ -n "$ROW_CODES" ] || return 1
  local s=" $1 " re="[^[:alnum:]_.-](${ROW_CODES})-([0-9]+)[^[:alnum:]_-]" m id
  while [[ $s =~ $re ]]; do
    m="${BASH_REMATCH[0]}"; id="${BASH_REMATCH[1]}-${BASH_REMATCH[2]}"
    [ -z "$ROW_NAMED" ] || [ "$ROW_NAMED" = "$id" ] || { ROW_NAMED=""; return 1; }
    ROW_NAMED="$id"
    # Cut through the id only: its trailing character is the next match's leading one.
    s="${s#*"${m%?}"}"
  done
  [ -n "$ROW_NAMED" ]
}

# load_row_answers: for each board row an answered ask's question names, the newest answer the
# human gave on it (answered_by human, or empty in a legacy file; never the judge, a hold or an
# agent): ROW_ANS_AT[<row>] (epoch), ROW_ANS_ID and ROW_ANS_SAID. The empty case is kept 2026-12-05
# (ar-7712): 171 answered asks from 2026-10-30 to 11-03 lack answered_by, and this reads every
# answered file with no window; drop it once agent-ask writes answered_by: human into them. An audit the human answered counts:
# it names the row in the judge's question it quotes. One awk over the answered files and one date.
load_row_answers() {
  declare -gA ROW_ANS_AT=() ROW_ANS_ID=() ROW_ANS_SAID=()
  local id by at said q rows=() ats=() ids=() saids=() eps=() i
  while IFS=$'\x1f' read -r id by at said q; do
    { [ -z "$by" ] || [ "$by" = human ]; } && [[ "$at" =~ ^[0-9]{4}- ]] && row_named "$q" || continue
    rows+=("$ROW_NAMED"); ats+=("$at"); ids+=("$id"); saids+=("$said")
  done < <(ask_files --all | xargs -r -d '\n' grep -lx 'status: answered' 2>/dev/null |
    xargs -r -d '\n' awk 'function out() { if (id != "") print id "\037" by "\037" at "\037" said "\037" q }
      FNR == 1 { out(); id = by = at = said = q = ""; seen_by = seen_at = 0 }
      /^id: / && id == "" { id = substr($0, 5) }
      /^answered_by: / && !seen_by++ { by = substr($0, 14) }
      /^answered_at: / && !seen_at++ { at = substr($0, 14) }
      /^answer: / && said == "" { said = substr($0, 9) }
      /^question: / && q == "" { q = substr($0, 11) }
      END { out() }')
  [ "${#rows[@]}" -gt 0 ] || return 0
  mapfile -t eps < <(printf '%s\n' "${ats[@]}" | date -f - +%s 2>/dev/null)
  # date skips a line it cannot read, so a short list is misaligned: use none of it.
  [ "${#eps[@]}" -eq "${#rows[@]}" ] || return 0
  for i in "${!rows[@]}"; do
    [ "${eps[$i]}" -gt "${ROW_ANS_AT[${rows[$i]}]:-0}" ] || continue
    ROW_ANS_AT[${rows[$i]}]="${eps[$i]}"; ROW_ANS_ID[${rows[$i]}]="${ids[$i]}"; ROW_ANS_SAID[${rows[$i]}]="${saids[$i]}"
  done
}

# row_landed <row> <posted epoch>: whether the queue item that works board row <row> (its slug is the
# row id; `agent-queue show` reads the active one, else the newest done) landed after the ask was
# posted: outcome landed, finished later. Sets ROW_LANDED_PR. Each row is read once per run (ROW_LANDED).
row_landed() {
  [ -n "${ROW_LANDED[$1]+set}" ] ||
    ROW_LANDED[$1]="$($AGENT_ASK_QUEUE_CMD show "$1" --json 2>/dev/null |
      jq -r 'select(.outcome == "landed") | "\(.finished // "" | try fromdateiso8601 catch 0)\t\(.pr // "")"' 2>/dev/null)"
  local at="${ROW_LANDED[$1]%%$'\t'*}"
  ROW_LANDED_PR="${ROW_LANDED[$1]#*$'\t'}"
  [[ "$at" =~ ^[0-9]+$ ]] && [ "$at" -gt "$2" ]
}

# dated_due <question> <posted epoch> <hours>: whether the question says today or tonight. Sets
# DATED_WORD and DATED_DUE, when the ask is moot: the end of the day it was posted on, or <hours>
# after it was posted when that is later, so an ask posted at 23:50 still gets its hours.
dated_due() {
  local q=" ${1,,} "
  [[ $q =~ [^a-z](today|todays|tonight|tonights|this\ (morning|afternoon|evening))[^a-z] ]] || return 1
  DATED_WORD="${BASH_REMATCH[1]%s}"
  DATED_DUE="$(date -d "$(date -d "@$2" +%F) +1 day" +%s 2>/dev/null)" || return 1
  [ "$DATED_DUE" -ge $(($2 + $3 * 3600)) ] || DATED_DUE=$(($2 + $3 * 3600))
}

cmd_recommend() {
  local id="${1:-}" opt="${2:-}"
  [ -n "$id" ] && [ -n "$opt" ] || { echo "usage: agent-ask recommend <id> <option> [why...]" >&2; return 2; }
  shift 2
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  local options; options="$(field "$f" options)"
  case "|$options|" in
    *"|$opt|"*) ;;
    *) echo "agent-ask recommend: '$opt' is not one of '$options'" >&2; return 2 ;;
  esac
  fm_set "$f" recommend "$opt"
  # A why belongs to the option it argued for, so a new recommendation replaces or clears it.
  fm_set "$f" recommend_why "$(oneline "$*")"
  # The asker changed its mind, and an `answer:` verdict would not notice at the deadline.
  [ "$(field "$f" status)" = pending ] && [ -n "$(field "$f" assume_at)" ] && drop_arm "$f"
  echo "recommend $id: $opt${*:+ ($*)}" >&2
}

# line <id> <text...>: append one line to a pending ask's context, " - <text>", under the ask's lock, so a
# later item joins an open ask instead of posting a second one (fleet-dispatch's decision sheet, one per
# board). rc 1, nothing written, when the ask is gone or no longer pending: the caller posts a new one. rc 3
# when the write failed on a pending ask, so the caller does not open a second one beside it.
cmd_line() {
  local id="${1:-}" f text rc=0
  [ -n "$id" ] && [ $# -ge 2 ] || { echo "usage: agent-ask line <id> <text...>" >&2; return 2; }
  shift
  text="$(oneline "$*")"
  [ -n "$text" ] || { echo "usage: agent-ask line <id> <text...>" >&2; return 2; }
  f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  (
    command -v flock >/dev/null 2>&1 && flock 9
    [ "$(field "$f" status)" = pending ] || exit 1
    FM_LOCKED=1 fm_set "$f" context "$(field "$f" context) - $text" || exit 3
  ) 9>"$(dirname "$f")/.lock" || rc=$?
  case $rc in
    0) ;;
    3) echo "agent-ask: could not write $id; nothing added" >&2; return 3 ;;
    *) echo "agent-ask: $id is not pending; nothing added" >&2; return 1 ;;
  esac
  queue_changed
}
