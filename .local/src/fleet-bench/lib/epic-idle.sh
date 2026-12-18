# shellcheck shell=bash
# fleet-bench lib/epic-idle.sh: how long each open epic has sat still and what holds it: last_moved, idle_h, head and blocked_by on every epic of `fleet-bench epics`, and the epic_idle_h chain KPI over them. The compute is the store op epic-idle (.local/src/fleet/src/bench/epic_idle.rs, which says what each field means); this gathers its reads.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# epics_idle <now> [--count | --reds BOUND]: epics_json's object on stdin, out with each epic's idle fields, or the
# epic_idle_h line, or its RED lines (store epic-idle). Its reads start before stdin is read, so they run beside the
# epics_json feeding it; under one with_reads the queue read is the one epics_json made. A read that failed is left
# off, which the op reads as unknown.
epics_idle() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_idle "$@"; return; }
  local t=$1 PAR PAR_PIDS s f args=()
  shift
  par_open || return 1
  par_go items epics_read_items
  par_go feed links_feed
  # shellcheck disable=SC2086 # the command and its flags are one setting
  par_go asks bench_read $BENCH_ASKS_ALL_CMD
  cat >"$PAR/ej"
  par_wait
  for s in items feed asks; do [ "$(<"$PAR/$s.rc")" = 0 ] && args+=("--$s" "$PAR/$s"); done
  f=$(ingest_path) && [ -r "$f" ] && args+=(--ingest "$f")
  bench_store epic-idle --now "$t" "${args[@]}" "$@" <"$PAR/ej"
}

# epics_idle_json <now> <project or ""> [epic-idle flags] -> epics_json's object with the idle fields (or what the
# flags print), both under one read cache
epics_idle_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_idle_json "$@"; return; }
  epics_json "$1" "$2" | epics_idle "$1" "${@:3}"
}

# chain_epics <now> -> epic_idle_h=<the most idle hours of a counted epic, 0 with none>, ? when a read failed (its
# stderr is dropped: the ? is the signal, as for every chain source)
chain_epics() { epics_idle_json "$1" "" --count 2>/dev/null; }
