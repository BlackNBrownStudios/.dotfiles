# shellcheck shell=bash
# fleet-bench lib/findings.sh: Conclusions over counted facts and what answered them: the findings, respond, loop and health subcommands.
# The rules, stamps, open list, loop episodes and the health join compute in the binary (bench_store, src/bench/findings.rs);
# this gathers what they read (Prometheus, merges, progress, Sentinel's watch states) and renders the tables.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# health: the fleet's parts joined to the watches that probe them. The parts list and each watch's
# `flows:` names come from sentinel-manifest, a watch's reading from Sentinel's own <watch>.state
# (the files triage reads), so this runs no probe and asks no model. A watch with no reading yet
# (state "new") is not a live probe: it shows beside its part but does not make it covered, unless
# Sentinel's state is younger than that watch's stale window, when it is PENDING (below).
# Rows: "<part> TAB <OK|TRIP/Q|TRIP|ERROR|PENDING|UNCOVERED> TAB <watch=STATE, ...>", then "! TAB <watch> TAB <name>"
# for a `flows:` name that is no part (a renamed Flows row, or a part left out of the list).
health_rows() {
  local parts tags w p s lastrun err rc began
  err=$(mktemp) || return 1
  # stderr stays out of the data and is shown only when the command fails
  parts=$($HEALTH_MANIFEST_CMD parts 2>"$err") || { say "health: cannot read the parts list: $(cat "$err")"; rm -f "$err"; return 1; }
  [ -n "$parts" ] || { rm -f "$err"; say "health: the parts list is empty"; return 1; }
  tags=$($HEALTH_MANIFEST_CMD tags "$TRIAGE_WATCHES" 2>"$err") || { say "health: cannot read the watch tags: $(cat "$err")"; rm -f "$err"; return 1; }
  rm -f "$err"
  # When Sentinel's state began: the oldest <watch>.since of a watch with a live manifest (a deleted
  # watch's leftover file would pin it old), which watch-companion-loop writes only on a state change,
  # so on a dir weeks old it is weeks old. A lease holder that starts with an empty dir
  # reads every watch once in name order, and a watch it has not reached yet has no state. Until that
  # watch's stale window has passed since the state began (watch_is_stale, the same rule as a reading),
  # it is PENDING, not new: fleet-health-coverage ran 10 minutes into such a sweep and named 16 parts
  # with live watches as unprobed (2026-12-17, ar-10182). No .since at all is no start, so "new" stands.
  began=$(while IFS=$'\t' read -r w p; do
    s=; [ -n "$w" ] && [ -r "$TRIAGE_WATCH_STATE/$w.since" ] && read -r s <"$TRIAGE_WATCH_STATE/$w.since"
    [[ "$s" =~ ^[0-9]+$ ]] && echo "$s"
  done <<<"$tags" | sort -n | awk 'NR == 1')
  # A dead Sentinel leaves every .state frozen, so a reading older than the watch's poll window
  # (sentinel-watch.sh, the rule every reader of a watch shares) is STALE, and counts as ERROR; so does an UNKNOWN one (below).
  tags=$(while IFS=$'\t' read -r w p; do
    [ -n "$w" ] || continue
    s=new; [ -r "$TRIAGE_WATCH_STATE/$w.state" ] && read -r s <"$TRIAGE_WATCH_STATE/$w.state"
    lastrun=""; [ -r "$TRIAGE_WATCH_STATE/$w.lastrun" ] && read -r lastrun <"$TRIAGE_WATCH_STATE/$w.lastrun"
    # Status 2 from either test is "could not read" (sentinel-watch.sh), so the reading is UNKNOWN, an ERROR
    # like STALE: never OK because the test failed, never TRIP because it could not look for a quarantine.
    case "$s" in OK|TRIP|ERROR) watch_is_stale "$TRIAGE_WATCHES/$w.yaml" "$lastrun" "${BENCH_NOW:-}"; rc=$?
      case "$rc" in 0) s=STALE ;; 1) ;; *) s=UNKNOWN ;; esac ;;
    new) if [ -n "$began" ]; then watch_is_stale "$TRIAGE_WATCHES/$w.yaml" "$began" "${BENCH_NOW:-}"; rc=$?
      case "$rc" in 0) ;; 1) s=PENDING ;; *) s=UNKNOWN ;; esac; fi ;; esac
    # A quarantined red (sentinel-watch.sh) is a warning, TRIP/Q: above OK, below TRIP, and the verdict
    # reads GAPS, not RED. A STALE or UNKNOWN reading still wins over it: a dead Sentinel is an ERROR.
    if [ "$s" = TRIP ]; then
      watch_quarantined "$TRIAGE_WATCH_STATE" "$w" "${BENCH_NOW:-}"; rc=$?
      case "$rc" in 0) s=TRIP/Q ;; 1) ;; *) s=UNKNOWN ;; esac
    fi
    printf '%s\t%s\t%s\n' "$w" "$p" "${s:-new}"
  done <<<"$tags")
  # The join and each part's worst reading: bench_store health-rows (src/bench/findings.rs).
  bench_store health-rows --parts <(printf '%s\n' "$parts") --tags <(printf '%s' "$tags")
}

cmd_health() {
  local rows cov=0 verdict
  while [ $# -gt 0 ]; do
    case "$1" in
      --coverage) cov=1 ;;
      *) say "usage: fleet-bench health [--coverage]"; return 2 ;;
    esac
    shift
  done
  rows=$(health_rows) || return 1
  if [ "$cov" = 1 ]; then
    # A PENDING part is "not read yet": its `unreadable:` line makes watch-companion-loop read the probe
    # UNKNOWN, not TRIP. It prints only when no part is UNCOVERED and no name stale, so it never hides a gap.
    rows=$(awk -F'\t' '$1 == "!" { gap[++g] = "stale flows name: " $2 " names " $3; next }
      $2 == "UNCOVERED" { gap[++g] = $1; next }
      $2 == "PENDING" { wait[++n] = "unreadable: " $1 ": no reading yet from " $3 " since Sentinel'\''s state began" }
      END { if (g) for (i = 1; i <= g; i++) print gap[i]; else for (i = 1; i <= n; i++) print wait[i] }' <<<"$rows")
    [ -z "$rows" ] || { echo "$rows"; return 1; }
    return 0
  fi
  verdict=$(awk -F'\t' '
    $1 == "!" { stale++; next }
    { n++; c[$2]++; if ($2 == "TRIP" || $2 == "ERROR") bad = bad (bad == "" ? "" : ", ") $1
      if ($2 == "TRIP/Q") q = q (q == "" ? "" : ", ") $1 }
    END {
      v = (c["TRIP"] + c["ERROR"] > 0) ? "RED" : (c["UNCOVERED"] + c["TRIP/Q"] + c["PENDING"] + stale > 0) ? "GAPS" : "GREEN"
      printf "fleet health %s: %d parts, %d OK, %d TRIP, %d ERROR, %d UNCOVERED", v, n, c["OK"], c["TRIP"], c["ERROR"], c["UNCOVERED"]
      if (c["TRIP/Q"] > 0) printf ", %d TRIP/Q", c["TRIP/Q"]
      if (c["PENDING"] > 0) printf ", %d PENDING", c["PENDING"]
      if (bad != "") printf " (down: %s)", bad
      if (q != "") printf " (quarantined: %s)", q
      if (stale > 0) printf ", %d stale flows names", stale
      printf "\n" }' <<<"$rows")
  awk -F'\t' '{ a[NR] = $1; b[NR] = $2; c[NR] = $3; if ($1 != "!" && length($1) > w) w = length($1) }
    END { for (i = 1; i <= NR; i++)
      if (a[i] == "!") printf "%-*s  %-9s  %s\n", w, "?", "STALE", b[i] " names " c[i]
      else printf "%-*s  %-9s  %s\n", w, a[i], b[i], c[i] }' <<<"$rows"
  echo "$verdict"
  grep -qE $'\t(TRIP|ERROR)\t' <<<"$rows" && return 1
  return 0
}

# finding_limits -> FINDING_DEFAULTS with each kpi-thresholds finding_<name>=<number> over it, as one object
finding_limits() {
  local file='{}'
  [ -r "$KPI_THRESHOLDS" ] && file=$(kpi_lines | grep -E '^finding_[a-z_]+=' | kv_json)
  bench_store finding-limits --defaults "$FINDING_DEFAULTS" --overrides "$file"
}

# finding_facts <now> -> everything the rules read, as one object; a source that could not be read is
# null. The bash reads Prometheus, the merges and the progress tail; bench_store finding-facts joins them
# (src/bench/findings.rs, which says how demand is averaged).
finding_facts() {
  local t="$1" s0 s1 s2
  s0=$(prom_snapshot "$t" match) && s1=$(prom_snapshot $((t - FINDING_SAMPLE_S))) && s2=$(prom_snapshot $((t - 2 * FINDING_SAMPLE_S))) \
    || s0='null' s1='null' s2='null'
  bench_store finding-facts --now "$t" --every "$FINDING_SAMPLE_S" --prom <(printf '%s\n' "$s0" "$s1" "$s2") \
    --merges <(merge_rows "$t") --progress <(progress_cat $((t - 86400)))
}

# finding_rows <facts> [limits] -> one object per rule firing now. Pure: the same facts give the same rows. The rules
# (blind, starved and what binds it, host-overload, throughput-drop) and their whys: src/bench/findings.rs.
finding_rows() { bench_store finding-rows --limits "${2:-$(finding_limits)}" --required "$FINDING_REQUIRED" <<<"$1"; }

# finding_stamp <now> [limits] -> rows on stdin with their episode. An episode is the time a rule first fired
# for a scope, and it outlives a gap shorter than finding_clear_min, so a rule that flickers is one
# episode and a recurrence is a new one. The fact is what the ledger pages once.
finding_stamp() {
  local prior=/dev/null
  [ -s "$FINDINGS" ] && prior=$FINDINGS
  bench_store finding-stamp --now "$1" --limits "${2:-$(finding_limits)}" --prior "$prior"
}

# finding_blind <scope> <source> <conclusion> -> one unstamped row, for a source no rule could read
finding_blind() { bench_store finding-blind --scope "$1" --source "$2" --conclusion "$3"; }

# findings_run <now>: evaluate and append. Never fails the sample that calls it, and a failed evaluation
# leaves a row, because no rows is what a healthy pass looks like. When not even the blind row can be
# made (the binary is missing or older than these ops), no pass is recorded, so the store reads stale.
findings_run() {
  local facts rows lim
  mkdir -p "$DIR"
  lim=$(finding_limits) || lim=''
  { [ -n "$lim" ] && facts=$(finding_facts "$1") && [ -n "$facts" ] && rows=$(finding_rows "$facts" "$lim" | finding_stamp "$1" "$lim"); } \
    || { rows=$(finding_blind findings "fleet-bench" "the rules could not be evaluated, so nothing here is a healthy read" | finding_stamp "$1" "$lim") && [ -n "$rows" ]; } \
    || return 0
  [ -z "$rows" ] || printf '%s\n' "$rows" >> "$FINDINGS"
  printf '%s\n' "$1" > "$FINDINGS_PASS"
}

# findings_open <now> -> the newest row of each finding still inside its episode, worst class first. A
# store nobody has evaluated lately says so first, because its emptiness is not health.
findings_open() {
  local store=/dev/null
  [ -s "$FINDINGS" ] && store=$FINDINGS
  bench_store findings-open --now "$1" --limits "$(finding_limits)" --store "$store" --pass "$FINDINGS_PASS"
}

cmd_findings() {
  case "${1:-}" in
    --run) findings_run "$(now)"; return ;;
    --json) findings_open "$(now)"; return ;;
    ""|--open) ;;
    *) say "usage: fleet-bench findings [--open|--json|--run]"; return 2 ;;
  esac
  local rows
  rows=$(findings_open "$(now)") || { say "findings: the store could not be read, so this is no healthy read"; return 1; }
  [ -n "$rows" ] || { echo "findings: none open"; return 0; }
  jq -r "$JQ_LIB"'[.decision_class, .rule, .scope, "since \(.episode | hm)", .conclusion + (if .cost != "" then " (\(.cost))" else "" end)] | @tsv' <<<"$rows" |
    awk -F'\t' '{ printf "%-8s %-15s %-24s %-15s %s\n", $1, $2, $3, $4, $5 }'
}

cmd_respond() {
  local fact="${1:-}" actor="${2:-}" action="${3:-}" ref="${4:-}"
  if ! [[ "$fact" =~ ^[a-z-]+\ [^\ ]+\ @[0-9]+$ ]] || [ -z "$actor" ] || [[ " $RESPONSE_ACTIONS " != *" $action "* ]]; then
    say "usage: fleet-bench respond '<rule> <scope> @<episode>' <actor> <${RESPONSE_ACTIONS// /|}> [ref]"
    return 2
  fi
  mkdir -p "$DIR"
  # bounded: a number, flag or timestamp
  jq -cn --argjson t "$(now)" --arg f "$fact" --arg a "$actor" --arg x "$action" --arg r "$ref" \
    '{epoch: $t, fact: $f, actor: $a, action: $x, ref: $r}' >> "$RESPONSES"
}

# loop_episodes <now> <since> -> one object per finding episode begun since <since> and seen on two
# samples or more (one is noise, as fleet-lead reads it), report class left out: when it reached class
# human, its responses, minutes from the episode to its first response that is not a page, whether
# it still fires, and dark.
loop_episodes() {
  local f=/dev/null r=/dev/null
  [ -s "$FINDINGS" ] && f=$FINDINGS
  [ -s "$RESPONSES" ] && r=$RESPONSES
  bench_store loop-episodes --now "$1" --since "$2" --limits "$(finding_limits)" --findings "$f" --responses "$r"
}

cmd_loop() {
  local t rows
  case "${1:-}" in ""|--json|--firing) ;; *) say "usage: fleet-bench loop [--json|--firing]"; return 2 ;; esac
  t=$(now)
  rows=$(loop_episodes "$t" $((t - LOOP_WINDOW_S))) || return 1
  if [ "${1:-}" = --json ]; then [ -z "$rows" ] || printf '%s\n' "$rows"; return 0; fi
  # The daily briefing's Needs you line: one sentence per dark episode still firing, nothing when none.
  if [ "${1:-}" = --firing ]; then
    # bounded: a number, flag or timestamp
    [ -z "$rows" ] || jq -rs --argjson t "$t" 'sort_by(.episode)[] | select(.dark and .open)
      | "Finding \(.fact) has been yours for \((($t - .human_at) / 60) | floor)m and still fires, with nothing done but a page. Run fleet-bench loop."' <<<"$rows"
    return 0
  fi
  [ -n "$rows" ] || { echo "loop: no finding episodes in 7d"; return 0; }
  jq -rs "$JQ_LIB"'
    "loop, 7d: \(length) episodes, \(map(select(.dark)) | length) dark (\(map(select(.dark and .open)) | length) still firing), \(map(.first_response_min | numbers) | median | if . == null then "no act recorded" else "first response after \(.)m median" end)",
    (sort_by(.episode)[] | [(if .dark then "DARK" elif .first_response_min != null then "\(.first_response_min)m" else "-" end),
       (if .open then "firing" else "cleared" end), .fact,
       (.responses | if length == 0 then "no response" else join(",") end)] | @tsv)' <<<"$rows" |
    awk -F'\t' 'NR == 1 { print; next } { printf "%-6s %-8s %-40s %s\n", $1, $2, $3, $4 }'
}
