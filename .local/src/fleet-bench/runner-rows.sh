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
# Off its lease's holder (fleet-lease held --lease L exit 1) a singleton is skipped, as in agentctl
# liveness. An unknown holder (exit 2) or no fleet-lease (127) counts it: a fault detector errs loud.
# One bad pass is a row, with no bad_streak debounce: a failed pass is work to fix, while the streak
# gates only the fleet-liveness page (ar-7123), and the row's key dedups the next pass's filing.
triage_runner_rows() {
  local c name sd v detail lease
  local -A held=()
  proof_lib && sd=$(proof_state_dir)
  [ -n "$sd" ] || return 0
  for c in "$LEDGER_CONF_DIR"/*.conf; do
    [ -e "$c" ] || continue
    grep -qE '^KIND=["'"'"']?call' "$c" && continue
    runner_off "$c" && continue
    if ! grep -qE '^SCOPE=["'"'"']?every-node' "$c"; then
      lease=$(sed -nE 's/^LEASE=["'"'"']?([a-z-]+).*/\1/p' "$c" | tail -1)
      lease=${lease:-fleet}
      if [ -z "${held[$lease]:-}" ]; then
        held[$lease]=1
        fleet-lease held --lease "$lease" >/dev/null 2>&1 || [ $? != 1 ] || held[$lease]=0
      fi
      [ "${held[$lease]}" = 1 ] || continue
    fi
    name=$(scheduled_runner "$c") || continue
    v=$(awk 'NR == 1 { print $1 }' "$sd/$name/last-outcome" 2>/dev/null)
    case "$v" in FAILED|STALLED) ;; *) continue ;; esac
    detail=$(grep "outcome=$v" "$sd/$name/activity.log" 2>/dev/null | tail -1 \
      | sed -E 's/^\[([0-9-]{10})[^]]*\] outcome=[A-Z]+ ?/\1 /; s/^([0-9-]{10}) .* (why: .*)$/\1 \2/' | cut -c1-100)
    printf 'fix(runner): %s is\tfix(runner): %s is %s: %s\t%s\n' "$name" "$name" "$v" "${detail:-no detail}" \
      "$([ "$v" = FAILED ] && echo '#high' || echo '#low')"
  done
}
