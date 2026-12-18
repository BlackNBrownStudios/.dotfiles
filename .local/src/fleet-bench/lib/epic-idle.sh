# shellcheck shell=bash
# fleet-bench lib/epic-idle.sh: how long each open epic has sat still and what holds it: last_moved, idle_h, head and blocked_by on every epic of `fleet-bench epics`, and the epic_idle_h chain KPI over them. The compute and the epics text view are the store op epic-idle (.local/src/fleet/src/bench/epic_idle.rs says what each field means, epics_view.rs prints the view); this gathers its reads.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# epics_idle_json <now> <project or ""> [--text | --count | --reds BOUND] -> epics_json's object with each epic's idle
# fields, or its text view, or the epic_idle_h line, or its RED lines (store epic-idle). The reads run beside
# epics_json, under one read cache, so the queue read is the one epics_json made. It fails when epics_json does; a
# read that failed is left off, which the op reads as unknown.
epics_idle_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads epics_idle_json "$@"; return; }
  local t=$1 PAR PAR_PIDS s f args=()
  par_open || return 1
  par_go ej epics_json "$t" "$2"
  par_go items epics_read_items
  par_go feed links_feed
  # shellcheck disable=SC2086 # the command and its flags are one setting
  par_go asks bench_read $BENCH_ASKS_ALL_CMD
  par_wait
  [ "$(<"$PAR/ej.rc")" = 0 ] || return 1
  for s in items feed asks; do [ "$(<"$PAR/$s.rc")" = 0 ] && args+=("--$s" "$PAR/$s"); done
  f=$(ingest_path) && [ -r "$f" ] && args+=(--ingest "$f")
  bench_store epic-idle --now "$t" "${args[@]}" "${@:3}" <"$PAR/ej"
}

# chain_epics <now> -> epic_idle_h=<the most idle hours of a counted epic, 0 with none>, ? when a read failed (its
# stderr is dropped: the ? is the signal, as for every chain source)
chain_epics() { epics_idle_json "$1" "" --count 2>/dev/null || echo "epic_idle_h=?"; }
