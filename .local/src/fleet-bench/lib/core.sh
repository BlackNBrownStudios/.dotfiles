# shellcheck shell=bash
# fleet-bench lib/core.sh: Shared helpers every concern and fleet-triage call: now, the bench_read wrapper, bench_store (the binary's readers), outcome and CI window readers, kv_json, the Prometheus snapshot readers, usage and main (the subcommand dispatch).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# agent-proof.sh owns the agentctl state dir and the last-outcome contract.
proof_lib() {
  local lib="${BENCH_LIB_DIR:-$HOME/.local/lib}/agent-proof.sh"
  # shellcheck source=/dev/null
  [ -f "$lib" ] && . "$lib"
}

report_outcome() { proof_lib && proof_outcome "$NAME" "$@"; }

now() { printf '%s' "${BENCH_NOW:-$(date +%s)}"; }

# with_reads <cmd...>: run the command inside one read cache (BENCH_READ_CACHE), removed after it,
# so the counts it takes read one snapshot of each source and read it once. Nested, it joins the
# open one. The concurrent sections of par_go keep their output in it too.
with_reads() {
  [ -z "${BENCH_READ_CACHE:-}" ] || { "$@"; return; }
  local BENCH_READ_CACHE rc traps
  traps=$(trap -p TERM INT HUP)
  BENCH_READ_CACHE=$(mktemp -d "${TMPDIR:-/tmp}/fleet-bench-reads.XXXXXX") || return 1
  trap 'rm -rf -- "$BENCH_READ_CACHE"; exit 143' TERM INT HUP
  "$@"; rc=$?
  trap - TERM INT HUP; eval "$traps"
  rm -rf -- "$BENCH_READ_CACHE"
  return "$rc"
}

# bench_read [--once] <cmd...> -> the command's output and status. Under with_reads each distinct command
# line runs once and every later caller gets that answer, a concurrent section included (it waits
# on the lock); outside one, the command just runs. A failed read is not kept, so the next caller
# tries it again; with --once the failure is kept too, for a read whose caller has an answer for
# "unread" and would only pay the failure again (the slots read, 0.9 s to fail on a host that
# cannot reach the workstation, ar-9142). The queue's done read alone is about 3 s and 10 MB, and
# the KPIs took it four times (ar-4590). A Rust reader keeps the same files (src/bench/sources_read.rs read_cached),
# so the two share one answer.
bench_read() {
  local once=0
  [ "${1:-}" != --once ] || { once=1; shift; }
  [ -n "${BENCH_READ_CACHE:-}" ] && command -v flock >/dev/null || { "$@"; return; }
  local f rc=0
  f="$BENCH_READ_CACHE/read.$(printf '%s\0' "$@" | sha1sum | cut -d' ' -f1)"
  {
    flock 9
    if [ "$once" = 1 ] && [ -e "$f.rc" ]; then
      rc=$(<"$f.rc"); rc=${rc:-1}
    elif [ ! -e "$f.ok" ]; then
      "$@" >"$f.out" 9>&- || rc=$?
      # the status of the run whose output .out holds; only a --once caller reads it
      if [ "$rc" -eq 0 ]; then : >"$f.ok"; rm -f -- "$f.rc"; else echo "$rc" >"$f.rc"; fi
    fi
    cat "$f.out"   # under the lock: a caller retrying a failed read rewrites the file
  } 9>"$f.lock"
  return "$rc"
}

# queue_view <agent-queue list args...> -> `agent-queue list --json <args>`, the queue reads of BENCH_ITEMS_CMD,
# BENCH_DONE_ITEMS_CMD, BENCH_ALL_ITEMS_CMD and TRIAGE_ITEMS_CMD.
queue_view() { agent-queue list --json --cached "$@"; }

# bench_store <op> ... -> the fleet-bench binary's native reader (.local/src/fleet/src/bench/cli.rs lists the ops).
bench_store() { "$SPLIT_BIN/fleet-bench" store "$@"; }

# outcomes_newest [<rows file>] [<keep>] -> the newest session-outcomes line per string session_id (its own reader
# rule: the last line that names it, files in C glob order), in session_id order; with a file, only the sessions
# its rows' session_id names; with <keep> (a jq filter), each newest line cut to what it gives. The binary folds
# the store (66k lines, 97 MB) in one pass and holds only the newest line per session; the jq reduce it replaced
# took 1.3 s and peaked at 1 GB when it slurped (ar-5068, agent-web-bug-bash-1207). A store the binary cannot read
# fails the call, as the jq did; pipefail in the subshell keeps that failure past the jq after it.
outcomes_newest() {
  (set -o pipefail; bench_store outcomes-newest --dir "$BENCH_OUTCOMES_DIR" ${1:+--rows "$1"} | jq -c "${2:-.}")
}

# bench_profile -> sets BENCH_PROFILE to the profile `notes config` names unless it is set; fails with none
bench_profile() {
  [ -n "${BENCH_PROFILE:-}" ] || BENCH_PROFILE=$(notes config 2>/dev/null | awk '$1 == "profile" { print $2; exit }')
  [ -n "$BENCH_PROFILE" ]
}


# usage: the verb list at the top of this file, through the line before its State note
usage() { awk 'NR > 1 { if (/^# State is/) exit; print }' "$0"; }

main() {
  case "${1:-}" in
    -h | --help) usage ;;
    *) usage >&2; return 2 ;;
  esac
}
# Rust or bash: Rust, `src/bench/`: the compute is there, and the gathering that stayed bash goes with the entry | carried by: ar-8112 (P38) | system: telemetry
