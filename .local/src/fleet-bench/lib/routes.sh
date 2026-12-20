# shellcheck shell=bash
# fleet-bench lib/routes.sh: The red routes, read only: triage_route and the `triage --route` and `--coverage` readers (triage_coverage, the watch readers), which reds and chain read and fleet-triage acts on. The binary does the work (`fleet-bench store`, .local/src/fleet/src/bench/routes.rs, which documents each); these names are its one-line wrappers.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# routes_store <op> ... -> that routes op, given the settings it reads: the route table, the watch
# manifests and state, the skills, and the key EREs, whose one home is lib/board-keys.sh.
routes_store() {
  local op=$1; shift
  bench_store "$op" --routes "$TRIAGE_ROUTES" --watches "$TRIAGE_WATCHES" --state "$TRIAGE_WATCH_STATE" \
    --skills "$BENCH_SKILLS_DIR" --system-skills "$TRIAGE_SYSTEM_SKILLS" --alert-watch "$TRIAGE_ALERT_WATCH" \
    --notes "$BENCH_NOTES_CMD" --key-ere "$WATCH_KEY_ERE" --reserved-ere "$WATCH_ROW_RESERVED_ERE" "$@"
}

# watch_fault <watch> -> the fault its evidence names, by its manifest's `fault:` ERE, no newline.
watch_fault() { routes_store watch-fault "$1"; }

# triage_route <rows> -> key, text, priority, route, cause, item tags, a row each.
triage_route() { routes_store triage-route <<<"$1"; }

# triage_coverage [--count] -> each runner whose SKILL names nothing ($BENCH_SKILL_CMD), each standing
# watch and runner no TRIAGE_ROUTES line resolves and each owned:<row> route whose row is not open, one
# a line (the binary's triage-coverage); --count says how many as routes_unresolved=N. An op that fails
# is a line too, so a check that did not run cannot read as clean.
triage_coverage() {
  routes_store triage-coverage --agents "$LEDGER_CONF_DIR" --skill-cmd "$BENCH_SKILL_CMD" "$@" && return
  [ "${1:-}" = --count ] && echo "routes_unresolved=?" || echo "routes: the coverage read failed"
}
