# shellcheck shell=bash
# kept.sh - fleet-bench's kept reads: kpi, rules and ledger, plain or --json, answered from the last run of the same
# verb and options. Each re-reads every outcome, the register's measures or the ledger's sources, 1 to 2 minutes on the
# lease holder at load 30 (2026-12-08, ar-7988), while what they count moves by the hour. Sourced by fleet-bench (main,
# and cmd_sample's kept_step).

: "${BENCH_KEPT_FRESH_S:=600}"   # a kept read younger than this is the answer, with no refresh # mechanism: the fleet-bench runner's cadence
: "${BENCH_KEPT_MAX_S:=86400}"   # one older, up to this, is still the answer while one refresh runs behind; past it the read runs now; 0 keeps nothing (tests) # mechanism: a day, past which a count is no answer for a daily read
: "${BENCH_KEPT_WAIT_S:=300}"   # how long a read with no kept result waits on one already running before it runs its own # mechanism: twice the slowest seen, kpi 112 s
: "${BENCH_KEPT_DIR:=${XDG_STATE_HOME:-$HOME/.local/state}/fleet-bench/kept}"   # <verb>[_<option>].out a kept read; derived, so host-local and out of the agent store
: "${BENCH_KEPT_KEEP_S:=21600}"   # kept_step refreshes a kept read this old, or never kept, one a sample pass # mechanism: six reads at one a 10-min pass all refresh within an hour, so missed passes still leave each under BENCH_KEPT_MAX_S
: "${BENCH_HOP_VERBS:=kpi}"   # the kept verbs a machine off the lease holder reads from the holder, whose kept result is the answer (ledger and rules read this machine's own sources)
: "${BENCH_HOP_CONNECT_S:=3}"   # seconds ssh to the holder may take to connect # mechanism: measured: a refused key answered in 0.53 s, 2026-12-16 (ar-10106); 3 s leaves 2 s of the 5 s for the holder's kept answer
: "${BENCH_KEPT_VERBS:=kpi ledger rules}"   # the verbs main answers through kept, which kept_step refreshes, plain and --json

# kept_holder <verb> [option...] -> the lease holder's name, rc 0, when this read is the holder's to answer: a verb in
# BENCH_HOP_VERBS, plain or --json, on a machine another one holds the lease on, and not already the holder's own hop.
kept_holder() {
  local verb=$1 a
  shift
  [ -z "${BENCH_HOLDER_HOP:-}${BENCH_KEPT_BEHIND:-}" ] || return 1
  [[ " $BENCH_HOP_VERBS " == *" $verb "* ]] || return 1
  for a in "$@"; do [ "$a" = --json ] || return 1; done
  bench_store holder-remote
}

# kept_hop <holder> <verb> [option...] -> the read as the holder answers it, from its own kept result, with its status.
# One that cannot reach the holder (ssh rc 255) is "unreadable: <why>" and 2, in under BENCH_HOP_CONNECT_S: this machine's
# own full read of what the holder's record holds ran 35 s to print nothing but nulls (ar-10106). The line goes to stdout,
# as fleet-dispatch's holder_hop does, but to stderr on --json, where a reader parses stdout.
kept_hop() {
  local h=$1 verb=$2 err rc=0 why line a json=0
  shift 2
  for a in "$@"; do [ "$a" != --json ] || json=1; done
  # shellcheck source=/dev/null
  declare -F fleet_host_run >/dev/null || . "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/fleet-hosts.sh" || return 1
  local FLEET_SSH_TIMEOUT=$BENCH_HOP_CONNECT_S
  # stdout passes through on fd 3; stderr is kept for fleet_ssh_why, then written out unless it is ssh's own failure, which the unreadable line names.
  { err=$(fleet_host_run "$h" env BENCH_HOLDER_HOP=1 fleet-bench "$verb" "$@" 2>&1 1>&3 3>&-) || rc=$?; } 3>&1
  [ "$rc" = 255 ] || { [ -z "$err" ] || printf '%s\n' "$err" >&2; return "$rc"; }
  why=$(fleet_ssh_why "$h" "$err") || true
  # a failure with no ssh line may be the holder's own command exiting 255: keep what it wrote
  case "$why" in *"no ssh line says why") [ -z "$err" ] || printf '%s\n' "$err" >&2 ;; esac
  line="unreadable: $verb answers on the fleet lease holder, and $why (rc 255)"
  if [ "$json" = 1 ]; then say "$line"; else echo "$line"; fi
  return 2
}

# kept_now <verb> [option...] -> the read made now, with its status. An option of ledger or rules past --json is the
# binary's own (this entry's path is how the ledger and gate-guard workflows reach it). The build is asked first: one
# older than this checkout may not know the verb and would send it back here, round and round.
kept_now() {
  case "$1:${2:-}" in
    kpi:*) cmd_kpi "${@:2}" ;;
    ledger: | ledger:--json) ledger_now ${2:+"$2"} ;;
    rules: | rules:--json) bench_store rules ${2:+"$2"} ;;
    *) "$SPLIT_BIN/fleet-bench" --version >/dev/null && "$SPLIT_BIN/fleet-bench" "$@" ;;
  esac
}

# kept <verb> [options] [--live] -> what kept_now prints, and its status. Off the lease holder a BENCH_HOP_VERBS read is
# the holder's answer instead (kept_hop). Only the plain and --json reads are kept:
# every other option (--check, --at, --trend, --scenarios ...) is a probe or a past time and runs now. --live runs
# the read now and keeps it. A run that fails keeps nothing, so the next read runs again.
kept() {
  local verb=$1 live=0 a f age h
  local -a opts=()
  shift
  for a in "$@"; do if [ "$a" = --live ]; then live=1; else opts+=("$a"); fi; done
  if h=$(kept_holder "$verb" "${opts[@]}"); then kept_hop "$h" "$verb" "$@"; return; fi
  f="$BENCH_KEPT_DIR/$verb${opts[0]:+_json}.out"
  case "${opts[*]}" in '' | --json) ;; *) f='' ;; esac
  if [ -z "$f" ] || [ "$BENCH_KEPT_MAX_S" = 0 ] || ! mkdir -p "$BENCH_KEPT_DIR" 2>/dev/null; then
    kept_now "$verb" "${opts[@]}"; return
  fi
  {
    # The refresh behind: one at a time, and none while a read runs now (it keeps the same file).
    if [ -n "${BENCH_KEPT_BEHIND:-}" ]; then
      unset BENCH_KEPT_BEHIND; flock -n 9 || return 0
      kept_refresh "$f" "$verb" "${opts[@]}" || true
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
  (kept_now "$verb" "$@") >"$f.$$" 9>&- || rc=$?   # a subshell: an exit in the read is its status here, and kept_step's sampler goes on
  if [ "$rc" = 0 ]; then mv -f -- "$f.$$" "$f"; rm -f -- "$f.err"; cat -- "$f"; else cat -- "$f.$$"; rm -f -- "$f.$$"; fi
  return "$rc"
}

# kept_refresh <file> <verb> [option] -> the read run now and kept, its output only in the kept file, and its status.
# One that fails leaves its output in <file>.err, which a read on a terminal names, and the next run that works removes it.
kept_refresh() {
  local f=$1
  if kept_run "$@" >"$f.err.$$" 2>&1; then rm -f -- "$f.err.$$"; else mv -f -- "$f.err.$$" "$f.err"; return 1; fi
}

# kept_step -> one kept read refreshed in the foreground, from cmd_sample (every 10 min, on the lease holder) and from
# `fleet-bench kept-step` (dotfiles-autopull's pass, on every machine): the one tried longest ago, once that is
# BENCH_KEPT_KEEP_S or it was never tried. Otherwise only a read refreshes a read, so one made once a day found its
# file past BENCH_KEPT_MAX_S and ran now: kpi 37 s, ledger 18 s on the holder (ar-10065), rules --json 18 s and
# ledger 8.5 s off it, where no sampler runs (ar-10317). A BENCH_HOP_VERBS read is kept only on the lease holder
# (fleet-lease held): off it the read is the holder's answer (kept_hop), and with no holder known a local one prints
# nulls (ar-10106). A failed refresh counts as a try (its .err), so a read that keeps failing waits
# its turn and does not hold the others. Not detached as kept_behind is: the runner's unit ends with the pass and
# takes its processes with it. No timeout of its own: its caller bounds it (the runner's MAX_RUNTIME, the autopull
# pass's cap), as nothing bounds the same read run by hand.
kept_step() {
  local v o f t pick='' pick_o='' pick_t=-1 hop=''
  [ "$BENCH_KEPT_MAX_S" != 0 ] && mkdir -p "$BENCH_KEPT_DIR" 2>/dev/null || return 0
  "${FLEET_LEASE:-fleet-lease}" held >/dev/null 2>&1 || hop=" $BENCH_HOP_VERBS "
  for v in $BENCH_KEPT_VERBS; do
    for o in '' --json; do
      t=$(kept_tried "$BENCH_KEPT_DIR/$v${o:+_json}.out")
      [[ $hop != *" $v "* ]] && [ "$t" -ge "$BENCH_KEPT_KEEP_S" ] && [ "$t" -gt "$pick_t" ] || continue
      pick=$v pick_o=$o pick_t=$t
    done
  done
  [ -n "$pick" ] || return 0
  f="$BENCH_KEPT_DIR/$pick${pick_o:+_json}.out"
  {
    flock -n 9 || { say "kept: $pick${pick_o:+ $pick_o} is being read now; it waits for the next pass"; return 0; }
    if kept_refresh "$f" "$pick" ${pick_o:+"$pick_o"}; then say "kept: $pick${pick_o:+ $pick_o} refreshed"
    else say "kept: the $pick${pick_o:+ $pick_o} refresh failed ($f.err); the last read stays"; fi
  } 9>"$f.lock"
  return 0
}

# kept_tried <file> -> seconds since the newer of the kept read and its failed refresh; BENCH_KEPT_MAX_S when neither
# has an age (never tried, or dated ahead of now): as due as a read can be
kept_tried() {
  local a e
  a=$(kept_age "$1"); e=$(kept_age "$1.err")
  if [ -n "$a" ] && [ -n "$e" ]; then echo $(( a < e ? a : e )); else echo "${a:-${e:-$BENCH_KEPT_MAX_S}}"; fi
}

# kept_behind <file> <verb> [option] -> one refresh of the kept read, detached so this read returns now (setsid: a
# caller's timeout or pipe closing does not end it), its output only in the kept file. None starts while one holds
# the lock: the check here costs one flock, where the started fleet-bench would load every lib to find the same.
kept_behind() {
  flock -n "$1.lock" true 2>/dev/null || return 0
  shift
  BENCH_KEPT_BEHIND=1 setsid -f "$BENCH_BIN/fleet-bench" "$@" </dev/null >/dev/null 2>&1 9>&- || true
}
# Rust or bash: Rust, `src/bench/`: the sample verbs native | carried by: hamster P253 | system: telemetry
