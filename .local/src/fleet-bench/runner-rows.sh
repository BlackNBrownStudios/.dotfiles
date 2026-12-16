# shellcheck shell=bash
# runner-rows.sh - triage_runner_rows, the runner half of fleet-bench triage_rows. Sourced by
# fleet-bench, whose LEDGER_CONF_DIR, scheduled_runner and proof_lib it uses; split out because
# fleet-bench is at its file cap (shape-grow).

# triage_runner_rows -> key, text and priority (tab-separated) for each scheduled runner whose
# last-outcome is FAILED (#high) or STALLED (#low), with the reason from its newest matching
# activity.log line. A singleton runner runs only on the holder of the lease its conf names (LEASE=,
# fleet when unset), so off that holder its last-outcome is whatever it said before the lease moved:
# a hand triage on razer filed comms STALLED from an 11-19 verdict while the holder ran it WORKED every
# 30 minutes (ar-6922), and again once razer took `fleet` while cachyos kept comms' `tools` lease.
# Off its lease's holder (fleet-lease tenure --lane exit 1) a singleton is skipped, as in agentctl
# liveness. An unknown holder (exit 2) or no fleet-lease (127) counts it: a fault detector errs loud.
# On the holder, a verdict written before this machine's tenure of the lease began (fleet-lease tenure)
# is skipped too: the runner may have run under another holder since, and its next run here writes a
# fresh verdict (a fault of its own from before a flap waits for that run). The workstation took `fleet` back on
# 2026-12-05 08:18 and reopened nightly-measure from its 12-02 FAILED while razer had run it WORKED
# three times since (ar-4272).
# One bad pass is a row, with no bad_streak debounce: a failed pass is work to fix, while the streak
# gates only the fleet-liveness page (ar-7123), and the row's key dedups the next pass's filing.
# The reason is cut at 200 characters, room for a train stop's cause: at 100, playground-train's
# "1 landed in 2 run(s); conduct exit 1: closed train #3933: its shape gate stopped on #3835" lost
# the PR it names, and the row read as a stop with an empty reason (ar-9301).
triage_runner_rows() {
  local name v detail sd
  proof_lib && sd=$(proof_state_dir)
  [ -n "$sd" ] || return 0
  while IFS=$'\t' read -r name v; do
    case "$v" in FAILED|STALLED) ;; *) continue ;; esac
    detail=$(grep "outcome=$v" "$sd/$name/activity.log" 2>/dev/null | tail -1 \
      | sed -E 's/^\[([0-9-]{10})[^]]*\] outcome=[A-Z]+ ?/\1 /; s/^([0-9-]{10}) .* (why: .*)$/\1 \2/' | cut -c1-200)
    printf 'fix(runner): %s is\tfix(runner): %s is %s: %s\t%s\n' "$name" "$name" "$v" "${detail:-no detail}" \
      "$([ "$v" = FAILED ] && echo '#high' || echo '#low')"
  done < <(runner_verdicts "$sd")
}

# runner_verdicts <state dir> -> name and verdict (tab-separated) of each scheduled runner this machine
# reads a verdict of, by the lease rules above; the verdict is empty when its last-outcome is unread.
# triage_rows files a row for a FAILED or STALLED one, and triage_retire closes the row of one that reads
# any other verdict (runner_cleared); a runner this machine skips reads nothing, so its row stays.
runner_verdicts() {
  local c name v ten rc at
  for c in "$LEDGER_CONF_DIR"/*.conf; do
    [ -e "$c" ] || continue
    grep -qE '^KIND=["'"'"']?call' "$c" && continue
    runner_off "$c" && continue
    name=$(scheduled_runner "$c") || continue
    v=$(awk 'NR == 1 { print $1 }' "$1/$name/last-outcome" 2>/dev/null)
    rc=0; ten=$(AGENTCTL_CONF_DIR="$LEDGER_CONF_DIR" fleet-lease tenure --lane "$(basename "$c" .conf)" 2>/dev/null) || rc=$?
    [ "$rc" != 1 ] || continue
    at=$(stat -c %Y "$1/$name/last-outcome" 2>/dev/null) || at=   # unread: counted, never hidden
    [ "$rc" != 0 ] || [[ ! "$ten" =~ ^[0-9]+$ ]] || [ -z "$at" ] || [ "$at" -ge "$ten" ] || continue
    printf '%s\t%s\n' "$name" "$v"
  done
}
