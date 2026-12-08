# shellcheck shell=bash
# fleet-bench lib/routes.sh: The red routes, read only: triage_route and the `triage --route` and `--coverage` readers (triage_coverage, triage_shape, the watch readers), which reds and chain read and fleet-triage acts on. The binary does the work (`fleet-bench store`, .local/src/fleet/src/bench/routes.rs, which documents each); these names are its one-line wrappers.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# routes_store <op> ... -> that routes op, given the settings it reads: the route table, the watch
# manifests and state, the skills, and the key EREs, whose one home is lib/board-keys.sh.
routes_store() {
  local op=$1; shift
  bench_store "$op" --routes "$TRIAGE_ROUTES" --watches "$TRIAGE_WATCHES" --state "$TRIAGE_WATCH_STATE" \
    --skills "$BENCH_SKILLS_DIR" --system-skills "$TRIAGE_SYSTEM_SKILLS" --alert-watch "$TRIAGE_ALERT_WATCH" \
    --notes "${BENCH_NOTES_CMD:-notes}" --key-ere "$WATCH_KEY_ERE" --reserved-ere "$WATCH_ROW_RESERVED_ERE" "$@"
}

# watch_row <watch> -> its manifest's `row: <type>(<area>)` when `notes row parse` reads it back.
# watch_fault <watch> -> the fault its evidence names, by its manifest's `fault:` ERE, no newline.
# watch_title <watch> <since epoch> -> its red row's title up to the expected state.
# watch_key <title> -> the key of that title.
watch_row() { routes_store watch-row "$1"; }
watch_fault() { routes_store watch-fault "$1"; }
watch_title() { routes_store watch-title "$1" "$2"; }
watch_key() { bench_store watch-key "$1"; }

# triage_shape <kind> <name>: the row a failure of that kind files, into the caller's text.
triage_shape() { text=$(routes_store triage-shape "$1" "$2"); }

# triage_route <rows> -> key, text, priority, route, cause, item tags, a row each.
triage_route() { routes_store triage-route <<<"$1"; }

# triage_coverage -> each standing watch and runner no TRIAGE_ROUTES line resolves (the binary's
# triage-coverage), each owned:<row> route whose row is not open (triage_owned_closed), and each
# runner whose SKILL names nothing (agentctl skill --dangling), one a line.
triage_coverage() {
  local out cov owned
  # Exit 1 is the answer "some are dangling"; any other failure means the check did not run, which
  # counts too, so a missing agentctl cannot read as clean.
  out=$(AGENTCTL_CONF_DIR="$LEDGER_CONF_DIR" $BENCH_SKILL_CMD 2>&1) || [ $? -eq 1 ] || out="the SKILL check failed: $out"
  [ -z "$out" ] || sed 's/^/skill /' <<<"$out"
  # A coverage read that fails counts as a line too, so it cannot read as clean.
  cov=$(routes_store triage-coverage --agents "$LEDGER_CONF_DIR") || { echo "routes: the coverage read failed"; return 0; }
  awk -F'\t' 'NF == 1' <<<"$cov"
  owned=$(awk -F'\t' 'NF == 2' <<<"$cov")
  [ -z "$owned" ] || triage_owned_closed "$owned"
}

# triage_owned_closed <key TAB row lines> -> "<key> owned:<row> <why>" for each owned route whose row
# is not open: closed, folded into another row, or on no board this host's notes reads (a host
# without an org's profile misses its rows). One `notes board --json --id` read, cached for the pass
# (bench_read), finds a row wherever it sits, any version, open or closed. An unreadable feed names
# each owned route unchecked, so a check that did not run cannot read as clean.
triage_owned_closed() {
  local key id feed
  local -a ids=()
  while IFS=$'\t' read -r key id; do ids+=(--id "$id"); done <<<"$1"
  feed=$(bench_read $BENCH_NOTES_CMD board --json "${ids[@]}" 2>/dev/null </dev/null) || feed=
  bench_store triage-owned-closed --pairs "$1" <<<"$feed"
}
