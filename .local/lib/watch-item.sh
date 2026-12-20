# shellcheck shell=bash
# watch-item.sh - the one check that a red item for a Sentinel watch may close ok: agent-land's
# watch_gate and agent-queue's move to done --status ok both read it (ar-5414), so a close by hand
# cannot claim a red is gone while its watch still trips.

# shellcheck source=board-keys.sh
. "$(dirname "${BASH_SOURCE[0]}")/board-keys.sh"   # key_watch: the one parser of a watch red's key

# red_causes -> the red causes triage would queue now, `<tags> TAB <key>` a line (`fleet-triage triage --causes`), for
# agent-queue's red-close-check store op (fleet queue/redclose.rs, its twin); RED_CAUSES_FILE, when set, is read instead (fleet-dispatch reap reads the list once a
# pass, reap_red_causes). rc non-zero when no fleet-triage is here, or the read fails or outlasts RED_CAUSES_TIMEOUT_S.
: "${RED_CAUSES_TIMEOUT_S:=60}"   # mechanism: a bound on one read, past which the close goes through, no operator choice; measured: six reads took 7.5 to 10.1 s on the workstation at load 2.6 to 5 (2026-12-16)
red_causes() {
  if [ -n "${RED_CAUSES_FILE:-}" ]; then cat "$RED_CAUSES_FILE"; return; fi
  command -v fleet-triage >/dev/null 2>&1 || return 1
  timeout "$RED_CAUSES_TIMEOUT_S" fleet-triage triage --causes 2>/dev/null
}

# ADOPT_WATCHES: the watches whose probes list the PRs adopt-prs owns (fleet-bench prs --check stranded and --check
# blocked). fleet-dispatch adopt-prs runs once for each probe of any of them while it reads TRIP (adopt_due) and
# rechecks each once it queues an owner (fleet src/dispatch/adopt.rs, recheck), and agent-land rechecks each when it lands an item adopt-prs
# filed (watch_gate_adopt), so the owner or the merge clears the red that minute, not at the next probe. pr-blocked is here since ar-9893: its ownerless conflicting and red PRs had no owner.
: "${ADOPT_WATCHES:=pr-stranded pr-blocked}"

# red_cause_needs <tags> <title> <merged> <proves_at> -> each cause: tag of a red item with no watch, merge or
# proves_at, one a line: the causes the red-close-check store op reads the list for. Nothing for any other item.
red_cause_needs() {
  [[ " $1 " == *" red "* ]] && [ -z "$(item_watch "$1" "$2")$3$4" ] || return 0
  tr ' ' '\n' <<<"$1" | sed -n 's/^cause://p'
}

# item_watch <tags> <title> -> the watch name when the item is a `red` item for a Sentinel watch
# (title `check(watch): <name> ...`, or a `row:` watch's `<row>: <name> flipped red <day>`; key_watch),
# empty otherwise.
item_watch() {
  [[ " $1 " == *" red "* ]] || return 0
  key_watch "$2" || return 0
}

# json_watch <item json> -> item_watch of a queue item's JSON: its tags, and its title or else its task's first line.
# Its Rust twin, and watch_close_held's, is the fleet crate's queue/redclose.rs (fleet-sessions' watch_wait_text reads
# those): change both together.
json_watch() {
  item_watch "$(jq -r '.tags // ""' <<<"$1")" "$(jq -r '.title // ((.task // "") | split("\n")[0])' <<<"$1")"
}

# watch_close_held <watch> [<epoch>] -> 0 while agent-land and agent-queue move done would refuse to close its red item ok: its
# last reading (watch-companion-loop's <name>.state under SENTINEL_STATE) is TRIP or ERROR, and neither exemption the
# close applies holds (watch_route_owned, watch_quarantine). The state file is read first, so a watch that reads OK
# costs no call: fleet-sessions' close verdict runs it every pass. The close itself still probes live. With <epoch>, it
# holds only on a reading taken at or after it (the loop's <name>.lastrun), so a reading older than the fix decides nothing.
watch_close_held() {
  local st=${SENTINEL_STATE:-$HOME/.local/state/watch-companion} at
  case "$(cat "$st/$1.state" 2>/dev/null)" in TRIP | ERROR) ;; *) return 1 ;; esac
  if [ -n "${2:-}" ]; then
    at=$(cat "$st/$1.lastrun" 2>/dev/null)
    [[ "$at" =~ ^[0-9]+$ && "$2" =~ ^[0-9]+$ ]] && [ "$at" -ge "$2" ] || return 1
  fi
  ! watch_route_owned "$1" >/dev/null && ! watch_quarantine "$1" >/dev/null
}

# watch_quarantine <watch>: prints "<owner> <until>" and returns 0 while a quarantine on the watch is in force (`watch-companion-loop quarantined` lists only those: name, until, owner, why). Its owner took the red on, so a PR that fixed a side fault does not say the red is gone, and the owner or the quarantine's lapse ends it. 1 when none, when the owner is `-`, and when the loop cannot say, so the probe's red stands. It reads no `.covers` file: a red beyond the quarantined one is the rollup's and triage's to count red and file its own item, and this close is only the item whose own red is the quarantined one.
watch_quarantine() {
  local list line
  # Read the whole list before matching: an awk that exits on its match SIGPIPEs the loop's later lines, and under the callers' pipefail (agent-queue, agent-land) that 141 hid every quarantine but the last line's (ar-7557).
  list=$(watch-companion-loop quarantined 2>/dev/null) || return 1
  line=$(awk -F'\t' -v w="$1" '$1 == w && $3 != "" && $3 != "-" { print $3, $2; exit }' <<<"$list")
  [ -n "$line" ] || return 1
  printf '%s\n' "$line"
}

# watch_probe <verb> <watch> [args...]: runs `watch-companion-loop <verb> <watch> [args...]` and prints one line. Returns 0 when the watch reads OK, is not known here (exit 2 with "no watch named"), or no loop is on PATH, the line saying which; 0 too when it trips (exit 1 with TRIP or ERROR in its output) but a quarantine holds it under an owner (watch_quarantine), the line naming owner and expiry, so a close says it; 75 when the loop could not take its lock (a caller retries); 1 when it still trips or the call failed, the line saying why. Exit 2 is also a usage error (a loop with no resolve), so only "no watch named" skips the check.
watch_probe() {
  local verb=$1 w=$2 out rc=0 q
  command -v watch-companion-loop >/dev/null 2>&1 || { echo "watch: $w not checked (no watch-companion-loop on PATH)"; return 0; }
  out=$(watch-companion-loop "$@" 2>&1) || rc=$?
  case "$rc" in
    0) echo "watch: $w OK" ;;
    2) [[ "$out" == *"no watch named $w"* ]] || { echo "watch-companion-loop $verb $w: $(printf '%s' "$out" | tail -n 1)"; return 1; }
       echo "watch: $w not known here (exit 2), skipping probe check" ;;
    75) echo "watch-companion-loop $verb $w could not take the lock (exit 75); re-run"; return 75 ;;
    *) if [ "$rc" = 1 ] && [[ "$out" =~ (TRIP|ERROR) ]] && q=$(watch_quarantine "$w"); then
         echo "watch: $w still trips on $verb, quarantined under ${q% *} until ${q##* }, so its close is not probed"; return 0
       fi
       echo "watch $w did not read OK on $verb (exit $rc)${out:+: $(printf '%s' "$out" | tail -n 1)}"; return 1 ;;
  esac
}

# watch_route_owned <watch>: 0 and the route when triage-routes sends the watch's red to `alert` or
# `owned:<row>`. Such an item's job is the ask or the owner, not the red (no merge clears an alert
# route's KPI), so it closes ok while the watch still trips, and cause_tries reads that close as the
# cause's owner. 1 for any other route, and when fleet-triage cannot say, so the probe decides.
watch_route_owned() {
  local r
  r=$(fleet-triage triage --route "watch $1" 2>/dev/null | cut -f2) || return 1
  case "$r" in alert | owned:?*) printf '%s\n' "$r"; return 0 ;; esac
  return 1
}
