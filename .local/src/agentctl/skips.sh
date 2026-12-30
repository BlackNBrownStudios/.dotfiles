# shellcheck shell=bash
# agentctl skips and leases: why a start was skipped (the stop hook), and which skipped or bad
# passes liveness holds a runner to, and the catch-up of a start a runners hold skipped. Sourced by .local/bin/agentctl, which defines STATE_DIR,
# runners_held, _stage_held, the LIVENESS_* tunables (the fault-count ones and LIVENESS_PEEK are set below) and the systemd readers these call.

# _lease_of <name> -> the singleton lease its conf names (LEASE=), fleet when it names none.
_lease_of() { local l; l=$(load_agent "$1" 2>/dev/null | kv_get LEASE); echo "${l:-fleet}"; }

# _skip_kvs <name>: the stop hook's state= and detail= for a start a start check skipped, one a line.
# Nothing for a skip because another machine holds the lane's lease: the status file is the last run here,
# and a fresh `updated` over it made that old content read as current on every machine off the holder
# (the workstation, 2026-12-07, ar-7982). The holder's own status is the lane's; `agentctl list` reads it.
# A skip this machine cannot explain (it holds the lane's lease, the runners holds and its stage are free, the runner is on) adds
# to skip_streak, which liveness pages on (_skip_standing); any other skip ends the streak.
# The first skip since the last start stamps skip_since, whatever skipped it but the lease (that fire ran on the
# holder) or the runner's own switch; a start removes it. Liveness reads its age (_skip_aged, ar-11646).
_skip_kvs() {
    local lease lrc n held on sf="$STATE_DIR/$1/skip_streak" ss="$STATE_DIR/$1/skip_since"
    rm -f "$STATE_DIR/$1/lease_skip"
    on=$(agent-core settings runner-enabled "$1" "$CONFIG_DIR/$1.conf")
    if [ "$on" != yes ]; then rm -f "$ss"; elif [ ! -e "$ss" ]; then { mkdir -p "${ss%/*}" && date +%s > "$ss"; } 2>/dev/null || :; fi
    if runners_held >/dev/null 2>&1; then rm -f "$sf"; printf '%s\n' state=idle "detail=held: $RUNNERS_HELD"; return 0; fi
    if held=$(_stage_held "$1"); then rm -f "$sf"; printf '%s\n' state=idle "detail=$held"; return 0; fi
    lease=$(fleet-lease held --lease "$(_lease_of "$1")" 2>&1) && lrc=0 || lrc=$?
    lease=${lease%%$'\n'*}
    case $lrc in
        # lease_skip: this fire was the holder's run, so liveness here does not hold it to one (_lease_skipped).
        1) { mkdir -p "$STATE_DIR/$1" && printf '%s\n' "${lease#fleet-lease: }" > "$STATE_DIR/$1/lease_skip"; } 2>/dev/null || : ;;
        2) printf '%s\n' state=error "detail=${lease#fleet-lease: }" ;;
    esac
    if [ "$lrc" != 0 ] || [ "$on" != yes ]; then
        rm -f "$sf"
        [ "$lrc" != 1 ] || rm -f "$ss"
        [ "$lrc" = 1 ] || [ "$lrc" = 2 ] || printf '%s\n' state=idle 'detail=a start condition skipped it'
        return 0
    fi
    n=$(cat "$sf" 2>/dev/null) && [[ "$n" =~ ^[0-9]+$ ]] || n=0
    n=$((n + 1))
    { mkdir -p "${sf%/*}" && printf '%s' "$n" > "$sf"; } 2>/dev/null || :
    printf '%s\n' state=idle "detail=skipped on the lease holder ($n in a row)"
}

# cmd_catch_up: start once each runner whose newest start a runners hold skipped, now that none stands.
# The skip's mark is its status line `detail=held: <runners hold>` (_skip_kvs), which the next start
# clears. A timer fire skipped by a hold is never retried, so a nightly lane missed every night of a
# pause until its next fire: the human's runners hold of 2026-12-23..28 left project-index's sheet sweep
# unrun and 40 closed rows past the Done window (ar-11820). runners-catch-up.path runs it on any change
# to the holds store: a release here, or one store-sync pulls. A singleton whose lease another machine
# holds is the holder's to run, so it is left alone. A hold that only lapses by --until changes no file;
# its lanes run at their next fire.
cmd_catch_up() {
    [ $# -eq 0 ] || die "usage: agentctl catch-up"
    local hrc=0 f n d started=0
    runners_held >/dev/null || hrc=$?
    case $hrc in
        0) echo "catch-up: $RUNNERS_HELD is held, nothing started"; return 0 ;;
        2) echo "catch-up: the runners holds could not be read, nothing started" >&2; return 1 ;;
    esac
    for f in "$STATE_DIR"/*/status; do
        [ -f "$f" ] || continue
        d=$(kv_get detail < "$f")
        case "$d" in "held: "*) d=${d#held: } ;; *) continue ;; esac
        case " ${RUNNERS_HOLDS[*]} " in *" $d "*) ;; *) continue ;; esac
        n=${f%/status}; n=${n##*/}
        # Only a timer's fire: a called or path-started runner's start carried its caller's arguments or
        # event, which a replay would not (agent-hold release wakes fleet-dispatch-kick itself).
        [ -n "$(load_agent "$n" 2>/dev/null | kv_get SCHEDULE)" ] || continue
        fleet-lease "$n" >/dev/null 2>&1 || continue
        if systemctl --user start --no-block "agentctl@$n.service"; then
            echo "catch-up: started $n, its last start skipped by $d"; started=$((started + 1))
        fi
    done
    echo "catch-up: $started started"
}

# _lease_skipped <name>: exit 0 when its armed timer's newest fire was skipped here because another machine
# held the lane's lease (lease_skip, written by the stop hook within LIVENESS_LEASE_SKIP_S of the fire; any
# other skip and any start remove it). That fire was the
# holder's run, judged by the holder's own liveness. The fleet lease moves between machines (a lapse, or
# the holder handing it to its first ready home), so the new holder's own record of a lane can be days
# older than the lane's last run, or missing: it paged "never reported an outcome" for each lane the old
# holder ran (ar-2940). Systemd's
# Result=exec-condition cannot say this: a restart of the user manager resets it to success.
_lease_skipped() {
    local t fired timer="agentctl-$1.timer"
    t=$(stat -c %Y "$STATE_DIR/$1/lease_skip" 2>/dev/null) && [ "$(systemd_show "$timer" ActiveState)" = active ] \
        && ! timer_seed "$timer" >/dev/null && fired=$(unit_epoch "$timer" LastTriggerUSec) \
        && [ $((fired - t)) -le 60 ] && [ $((t - fired)) -le "$LIVENESS_LEASE_SKIP_S" ]
}

# _skip_standing <name>: exit 0, printing the liveness fault, once its skip_streak reaches
# LIVENESS_SKIP_STREAK and its last start was still a skip (a count left from before a run reads
# nothing). The caller asks only on the lane's lease holder with the runners holds free.
_skip_standing() {
    local s
    s=$(cat "$STATE_DIR/$1/skip_streak" 2>/dev/null) && [[ "$s" =~ ^[0-9]+$ ]] && [ "$s" -ge "$LIVENESS_SKIP_STREAK" ] \
        && [ "$(unit_result "$1")" = exec-condition ] || return 1
    printf '%s: %s starts in a row skipped on the lease holder with the runners holds free (its start checks: %s)\n' \
        "$1" "$s" "$STATE_DIR/$1.stderr.log"
}

# _skip_aged NAME NOW: exit 0, printing for how long, once every start of NAME since its skip_since stamp was
# a skip for LIVENESS_SKIP_AGE_S or more and its last start was still one. A runners or stage hold left on, or
# a start check that keeps failing, ran nothing for days and paged nothing: project-index swept no sheet
# from 2026-12-23 to 12-28 under the human's runners hold (ar-11646).
_skip_aged() {
    local s
    s=$(cat "$STATE_DIR/$1/skip_since" 2>/dev/null) && [[ "$s" =~ ^[0-9]+$ ]] && [ $(($2 - s)) -ge "$LIVENESS_SKIP_AGE_S" ] \
        && [ "$(unit_result "$1")" = exec-condition ] || return 1
    fmt_dur $(($2 - s))
}

# Every start skipped on exec-condition for this long (skip_since) is a liveness fault whatever skipped it, a
# runners hold included: 2 days, as ar-11646 asked.
LIVENESS_SKIP_AGE_S=172800

# _skip_aged_fault NAME NOW STOPPED: cmd_liveness's check of _skip_aged. 0 with NAME's fault line printed; 3 when
# it is aged but pages nothing on its own line (under a runners hold, STOPPED=1, it joins cmd_liveness's `aged`
# for _held_skips_fault; or its streak is short); 1 when it is not aged.
_skip_aged_fault() {
    local age
    age=$(_skip_aged "$1" "$2") || return 1
    [ "$3" = 0 ] || { aged+=("$1 ($age)"); return 3; }
    _fault "$1" skip-aged "$2" '%s: every start skipped on exec-condition for %s (%s; its start checks: %s)' \
        "$1" "$age" "$(status_get "$1" detail)" "$STATE_DIR/$1.stderr.log" || return 3
}

# _held_skips_fault NOW: the one fleet line (key .liveness/held-skips) naming the runners hold (cmd_liveness's
# LIVENESS_HELD) and every runner in `aged`; 0 with it printed, 1 when none or its streak is short.
_held_skips_fault() {
    _fault_load .liveness/held-skips
    [ "${#aged[@]}" -gt 0 ] || return 1
    _fault .liveness/held-skips held-skips "$1" 'fleet: %s runner(s) skipped every start for 2 days or more under a runners hold (%s): %s' \
        "${#aged[@]}" "$LIVENESS_HELD" "$(IFS=,; printf '%s' "${aged[*]}" | sed 's/,/, /g')"
}

# _outcome_standing NAME - NAME's FAILED or STALLED has held for LIVENESS_BAD_STREAK passes in a
# row (proof_report's bad_streak). A bad verdict with no count on file came from a writer other
# than proof_report, so it stands: liveness fails closed. A bad verdict that does not stand is
# no fault itself, so cmd_liveness falls through to its fire check for it on purpose.
_outcome_standing() {
    local s
    s=$(cat "$STATE_DIR/$1/bad_streak" 2>/dev/null) || return 0
    [[ "$s" =~ ^[0-9]+$ ]] || return 0
    [ "$s" -ge "$LIVENESS_BAD_STREAK" ]
}

# _fail_filed NAME - a session item owns NAME's FAILED: fail_filed, which job_fail_session writes once that item is on the
# queue, holds "<epoch the failed run finished> <item slug>". Not when last-outcome was written after that run (a later
# start, or the runner's command run by hand), nor when the item ended other than ok or does not read: then the FAILED is
# a fault again. Why: a red release held fleet-liveness red until the next release, though an item owned it (ar-2940).
_fail_filed() {
    local at slug
    read -r at slug 2>/dev/null < "$STATE_DIR/$1/fail_filed" && [[ "$at" =~ ^[0-9]+$ ]] || return 1
    [ "$(stat -c %Y "$(_outcome_file "$1")")" -le "$at" ] || return 1
    agent-queue show "$slug" --json 2>/dev/null | jq -e '.state != "done" or .status == "ok"' >/dev/null
}

# A FAILED on a runner with no SCHEDULE and no AUTOSTART (a job, an event or a hand start put it on the roster) that
# no fail_filed item owns is a liveness fault for this long after its run (last-outcome's mtime). Past that a
# counting pass hands it to a board row (_fail_handoff), since no timer will run it again to clear the verdict.
# Why: game-build's FAILED of 2026-12-22 had no item and held fleet-liveness red for days, 9 urgent pages (ar-11940).
LIVENESS_UNSCHEDULED_FAIL_S=86400
LIVENESS_HANDOFF_BOARD=agent-runtime

# _fail_handoff NAME SCHEDULE AUTOSTART NOW - 0 when NAME's FAILED is a board row's: NAME has no SCHEDULE and no
# AUTOSTART, the run is LIVENESS_UNSCHEDULED_FAIL_S old, and its row is filed. A counting pass (not --peek) files it
# once per run with `notes ptask add` (0 filed, 3 an open twin, 4 to the outbox, which inbox-triage files) under the
# vouched origin agentctl (this script's name) and the cause runner-failed:NAME, so a later run's FAILED joins an
# open row for NAME rather than filing a second, and
# records the run's epoch in fail_posted; any other exit leaves the fault standing, so it is tried again next pass.
# A later run rewrites last-outcome, so its FAILED is a fault again until it ages or an item owns it.
_fail_handoff() {
    local f at posted why rc=0
    [ -z "$2" ] && [ "$3" != yes ] || return 1
    f=$(_outcome_file "$1"); at=$(stat -c %Y "$f") || return 1
    [ $(($4 - at)) -ge "$LIVENESS_UNSCHEDULED_FAIL_S" ] || return 1
    read -r posted 2>/dev/null < "$STATE_DIR/$1/fail_posted" && [ "$posted" = "$at" ] && return 0
    [ "$LIVENESS_PEEK" = 0 ] || return 1
    why=$(grep -a 'outcome=FAILED' "$STATE_DIR/$1/activity.log" 2>/dev/null | tail -n 1 | cut -c1-300)
    notes ptask "$LIVENESS_HANDOFF_BOARD" --owner agent add \
        "fix(runner): $1 FAILED on $(date -d "@$at" +%F) and nothing will run it again: rerun it or close the row #high #size/s" \
        --detail "agentctl liveness handed this off after $((LIVENESS_UNSCHEDULED_FAIL_S / 3600))h; last run: ${why:-no activity.log line}; state $STATE_DIR/$1" \
        --origin agentctl --cause "runner-failed:$1" >/dev/null 2>&1 || rc=$?
    case $rc in 0|3|4) printf '%s\n' "$at" > "$STATE_DIR/$1/fail_posted" ;; *) return 1 ;; esac
}

# Every liveness line pages only when the same fault shows on this many liveness passes in a row (fault_streak
# in the runner's state dir; a fleet-level line's under $STATE_DIR/.liveness/<key>). A run slow to start or a unit
# between restarts looks like one for a single 15-minute pass: ar-7120 counted 6 urgent trips in 7 hours, each back
# to normal on the next pass, and 12 more after ar-7908 from the lines it left out (the lease line, FAILED: ar-8865).
LIVENESS_FAULT_STREAK=2
# A liveness run this soon after the one that last counted a fault is the same pass (a hand run), so it
# adds nothing; the watch's passes are 15 minutes apart.
LIVENESS_PASS_GAP_S=600
# A count older than this is no longer "in a row" (the watch paused, the machine off): the fault starts again at one.
LIVENESS_PASS_STALE_S=2700
# 1 (liveness --peek): print every fault standing now and count none. The hub and agent-web read it: each read
# counted a pass, so two reads 10 minutes apart paged (ar-8865), and a display that cannot page needs no streak,
# which also shows faults on a machine where the watch never counts (no fault_streak file there).
LIVENESS_PEEK=0

# _fault_load NAME - read NAME's fault_streak (a "<fault> <passes>" line) into FAULT_KEY, FAULT_N and
# FAULT_T (its mtime, the last counted pass), then remove it. cmd_liveness calls this for each runner and
# fleet-level key before its checks: a pass whose checks name no fault for it leaves the file gone, which is how
# the count clears. A peek reads and removes nothing.
_fault_load() {
    local f="$STATE_DIR/$1/fault_streak"
    FAULT_KEY=""; FAULT_N=0; FAULT_T=0
    [ "$LIVENESS_PEEK" != 1 ] && [ -e "$f" ] || return 0
    read -r FAULT_KEY FAULT_N 2>/dev/null < "$f" || :
    [[ "$FAULT_N" =~ ^[0-9]+$ ]] || FAULT_N=0
    FAULT_T=$(stat -c %Y "$f" 2>/dev/null) || FAULT_T=0
    rm -f "$f" 2>/dev/null || :
}

# _fault NAME FAULT NOW FORMAT [ARG...] - count NAME's FAULT for this pass and, when it has stood for
# LIVENESS_FAULT_STREAK passes in a row, print the FORMAT line and exit 0 (1: not yet).
# A different fault, or a count older than LIVENESS_PASS_STALE_S, restarts the count at one; a run within
# LIVENESS_PASS_GAP_S of the last counted pass is that pass again. A count that cannot be written stands: liveness fails closed.
# A peek prints the line at once and counts nothing.
_fault() {
    local f="$STATE_DIR/$1/fault_streak" n=1 t=$3
    if [ "$FAULT_KEY" = "$2" ] && [ "$FAULT_N" -gt 0 ] && [ $(($3 - FAULT_T)) -le "$LIVENESS_PASS_STALE_S" ]; then
        n=$FAULT_N; t=$FAULT_T
        [ $(($3 - FAULT_T)) -ge "$LIVENESS_PASS_GAP_S" ] && { n=$((n + 1)); t=$3; }
    fi
    if [ "$LIVENESS_PEEK" != 1 ] && mkdir -p "${f%/*}" 2>/dev/null && printf '%s %s\n' "$2" "$n" > "$f" 2>/dev/null && touch -d "@$t" "$f" 2>/dev/null; then
        [ "$n" -ge "$LIVENESS_FAULT_STREAK" ] || return 1
    fi
    # shellcheck disable=SC2059
    printf "$4\n" "${@:5}"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch
