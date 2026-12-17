# shellcheck shell=bash
# kept.sh - fleet-bench's kept reads: kpi, rules and ledger, plain or --json, answered from the last run of the same
# verb and options. Each re-reads every outcome, the register's measures or the ledger's sources, 1 to 2 minutes on the
# lease holder at load 30 (2026-12-08, ar-7988), while what they count moves by the hour. Sourced by fleet-bench (main).
# The sampler keeps them warm (kept_step), so on the holder no read waits on a run of its own (ar-10065).

: "${BENCH_KEPT_FRESH_S:=600}"   # a kept read younger than this is the answer, with no refresh # mechanism: the fleet-bench runner's cadence
: "${BENCH_KEPT_MAX_S:=86400}"   # one older, up to this, is still the answer while one refresh runs behind; past it the read runs now; 0 keeps nothing (tests) # mechanism: a day, past which a count is no answer for a daily read
: "${BENCH_KEPT_WAIT_S:=300}"   # how long a read with no kept result waits on one already running before it runs its own # mechanism: twice the slowest seen, kpi 112 s
: "${BENCH_KEPT_DIR:=${XDG_STATE_HOME:-$HOME/.local/state}/fleet-bench/kept}"   # <verb>[_<option>].out a kept read; derived, so host-local and out of the agent store

: "${BENCH_KEPT_KEEP_S:=21600}"   # the sampler refreshes a kept read older than this, oldest first, one a pass # mechanism: six reads at one a 10-min pass refresh within the hour, so passes missed for hours still leave each read under BENCH_KEPT_MAX_S
KEPT_READS="kpi ledger rules"   # the verbs kept, each plain and --json; core.sh routes them through kept

# kept <verb> [options] [--live] -> what cmd_<verb> prints, and its status. Only the plain and --json reads are kept:
# every other option (--check, --at, --trend, --scenarios ...) is a probe or a past time and runs now. --live runs
# the read now and keeps it. A run that fails keeps nothing, so the next read runs again.
kept() {
  local verb=$1 live=0 a f age
  local -a opts=()
  shift
  for a in "$@"; do if [ "$a" = --live ]; then live=1; else opts+=("$a"); fi; done
  f="$BENCH_KEPT_DIR/$verb${opts[0]:+_json}.out"
  case "${opts[*]}" in '' | --json) ;; *) f='' ;; esac
  if [ -z "$f" ] || [ "$BENCH_KEPT_MAX_S" = 0 ] || ! mkdir -p "$BENCH_KEPT_DIR" 2>/dev/null; then
    "cmd_$verb" "${opts[@]}"; return
  fi
  {
    # The refresh behind: one at a time, and none while a read runs now (it keeps the same file). One that fails
    # leaves its output in <file>.err, which a read on a terminal names, and the next run that works removes it.
    if [ -n "${BENCH_KEPT_BEHIND:-}" ]; then
      unset BENCH_KEPT_BEHIND; flock -n 9 || return 0
      if kept_run "$f" "$verb" "${opts[@]}" >"$f.err.$$" 2>&1; then rm -f -- "$f.err.$$"; else mv -f -- "$f.err.$$" "$f.err"; fi
      return 0
    fi
    age=$(kept_age "$f")
    if [ "$live" = 0 ] && [ -n "$age" ] && [ "$age" -lt "$BENCH_KEPT_MAX_S" ]; then
      kept_print "$f" "$age"
      [ "$age" -lt "$BENCH_KEPT_FRESH_S" ] || kept_behind "$f" "$verb" "${opts[@]}"
      return 0
    fi
    # Nothing kept or too old: run it now, but after a read already running, whose result may serve. --live waits on
    # none: it runs now, whatever runs behind.
    if [ "$live" = 1 ]; then flock -n 9 || true; else flock -w "$BENCH_KEPT_WAIT_S" 9 || true; fi
    age=$(kept_age "$f")
    if [ "$live" = 0 ] && [ -n "$age" ] && [ "$age" -lt "$BENCH_KEPT_FRESH_S" ]; then kept_print "$f" "$age"; return 0; fi
    kept_run "$f" "$verb" "${opts[@]}"
  } 9>"$f.lock"
}

# kept_age <file> -> its age in seconds; nothing when it is missing or dated ahead of now (no age to trust)
kept_age() {
  local m a
  m=$(stat -c %Y -- "$1" 2>/dev/null) || return 0
  a=$(( $(date +%s) - m ))
  [ "$a" -lt 0 ] || echo "$a"
}

# kept_print <file> <age> -> the kept output; on a terminal, how old it is on stderr (a reader of the JSON sees only it)
kept_print() {
  cat -- "$1"
  [ ! -t 2 ] || say "kept $(( $2 / 60 )) min ago$([ "$2" -lt "$BENCH_KEPT_FRESH_S" ] || echo ', a fresh read runs behind')$([ ! -s "$1.err" ] || echo ", the last refresh failed ($1.err)"); --live reads now"
}

# kept_run <file> <verb> [option] -> the verb run now, its output kept in <file> when it exits 0, printed, and its status
kept_run() {
  local f=$1 verb=$2 rc=0
  shift 2
  "cmd_$verb" "$@" >"$f.$$" 9>&- || rc=$?
  if [ "$rc" = 0 ]; then mv -f -- "$f.$$" "$f"; rm -f -- "$f.err"; cat -- "$f"; else cat -- "$f.$$"; rm -f -- "$f.$$"; fi
  return "$rc"
}

# kept_behind <file> <verb> [option] -> one refresh of the kept read, detached so this read returns now (setsid: a
# caller's timeout or pipe closing does not end it), its output only in the kept file. None starts while one holds
# the lock: the check here costs one flock, where the started fleet-bench would load every lib to find the same.
kept_behind() {
  flock -n "$1.lock" true 2>/dev/null || return 0
  shift
  BENCH_KEPT_BEHIND=1 setsid -f "$BENCH_BIN/fleet-bench" "$@" </dev/null >/dev/null 2>&1 9>&- || true
}

# kept_step -> the sampler's step: the oldest of the six kept reads, when it is older than BENCH_KEPT_KEEP_S or was
# never kept, refreshed in the foreground, so a read on the holder answers from a kept result even after a day no
# one read it (kpi 37 s and ledger 18 s on razer on 2026-12-15, each past BENCH_KEPT_MAX_S). One a pass, never
# detached: a refresh started behind would die with the runner's unit, and two at once sum past a GB each (agent-web,
# 2026-12-06). It runs as the refresh behind does, so a read holding the lock skips it and a failure is kept in .err.
kept_step() {
  local verb opt f age oldest='' max=-1 err
  [ "$BENCH_KEPT_MAX_S" != 0 ] || return 0
  for verb in $KEPT_READS; do
    for opt in '' --json; do
      f="$BENCH_KEPT_DIR/$verb${opt:+_json}.out"
      age=$(kept_age "$f")
      age=${age:-2147483647}   # never kept, or dated ahead of now: before any kept one
      [ "$age" -gt "$max" ] || continue
      max=$age oldest="$verb${opt:+ $opt}"
    done
  done
  [ "$max" -ge "$BENCH_KEPT_KEEP_S" ] || return 0
  f="$BENCH_KEPT_DIR/${oldest/ --/_}.out"
  err=$(stat -c %Y -- "$f.err" 2>/dev/null) || err=''
  # shellcheck disable=SC2086  # the verb and its option are words
  BENCH_KEPT_BEHIND=1 "$BENCH_BIN/fleet-bench" $oldest </dev/null >/dev/null 2>&1 9>&- || true
  # an .err this refresh left (one from an earlier failure was said then, and stays when a read held the lock)
  if [ -e "$f.err" ] && [ "$(stat -c %Y -- "$f.err")" != "$err" ]; then
    say "kept: the refresh of fleet-bench $oldest failed; the last kept read stays ($f.err)"
  fi
}
