# shellcheck shell=bash
# fleet-bench lib/routes.sh: The red routes, read only: triage_route and the `triage --route` and `--coverage` readers (triage_coverage, triage_shape, system_note, the watch and alert system ids), which reds and chain read and fleet-triage acts on.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# watch_system_ids <watch> -> the ids its manifest's `system:` names, space-separated: one line,
# `system: ci` or `system: [ci, tests]` (the forms SENTINEL.md shows), quotes and a comment dropped.
watch_system_ids() {
  local ids
  ids=$(awk '/^system:/ { sub(/^system:[[:space:]]*/, ""); sub(/[[:space:]]#.*/, ""); gsub(/["'"'"'\[\],]/, " "); print; exit }' "$TRIAGE_WATCHES/$1.yaml" 2>/dev/null)
  echo $ids
}

# watch_row <watch> -> its manifest's `row: <type>(<area>)`, the row its trip files in place of a
# check(watch) row (sentinel SKILL.md, "How other agents register watches"); nothing when it has none
# or one watch_row_ok refuses (not a row type and area by `notes row parse`, or a prefix another row
# kind owns), as `sentinel-manifest validate --strict` does, so a typo files the plain row, never a
# key no reader parses.
watch_row() {
  local r
  r=$(awk '/^row:/ { sub(/^row:[[:space:]]*/, ""); sub(/[[:space:]]+#.*/, ""); gsub(/["'"'"']/, ""); sub(/[[:space:]]+$/, ""); print; exit }' "$TRIAGE_WATCHES/$1.yaml" 2>/dev/null)
  [ -n "$r" ] || return 0
  watch_row_ok "$r" && { printf '%s\n' "$r"; return 0; }
  [ $? = 1 ] || say "triage: notes row parse could not read $1's row: $r, so it files the check(watch) row"
  return 0
}

# watch_fault <watch> -> the fault its red stands for: the first capture group of its manifest's
# `fault: '<ERE>'` on the first red line of its evidence (watch_red_lines, the line its row's why
# names). A watch whose one sensor many faults trip (fleet-liveness, one per runner) then gives each
# fault its own cause, fix ladder and spent ask, so a new fault does not inherit the last one's spent
# tries (ar-7122). Nothing when it declares none, the line does not match or the group is empty: its
# cause is the watch's alone. The value is bare or single-quoted with no comment (`validate --strict`
# refuses one this awk reads unlike YAML). The capture is cut to 60 characters, each outside
# [A-Za-z0-9._/~-] an underscore, so it is one word in the ask's --blocker and the TSV rows. With
# several faults red, the first red line's names the cause, so the probe prints them in a stable order.
watch_fault() {
  local re line
  re=$(awk '/^fault:/ { sub(/^fault:[[:space:]]*/, ""); sub(/[[:space:]]+$/, "")
         if ($0 ~ /^'"'"'.*'"'"'$/) { $0 = substr($0, 2, length($0) - 2); gsub(/'"''"'/, "'"'"'") }
         print; exit }' "$TRIAGE_WATCHES/$1.yaml" 2>/dev/null)
  [ -n "$re" ] || return 0
  line=$(watch_red_lines "$TRIAGE_WATCH_STATE/$1.out" | awk 'NR == 1')
  [[ "$line" =~ $re ]] || return 0
  line=${BASH_REMATCH[1]:-}
  line=${line//[^A-Za-z0-9._\/~-]/_}
  printf '%s' "${line:0:60}"
}

# watch_title <watch> <since epoch> -> its red row's title up to the expected state: with a `row:`,
# `<row>: <watch> flipped red <day it tripped>`, which is also its key (lib/board-keys.sh
# WATCH_KEY_ERE), so a pass on the same trip refreshes the one row and a new trip files a new one
# (ar-6249); else `check(watch): <watch> tripped since <day>`, keyed without the day.
# watch_key <title> -> the key of that title.
watch_title() {
  local row
  row=$(watch_row "$1")
  if [ -n "$row" ]; then printf '%s: %s flipped red %s\n' "$row" "$1" "$(date -d "@$2" +%Y-%m-%d)"
  else printf 'check(watch): %s tripped since %s\n' "$1" "$(date -d "@$2" +%Y-%m-%d)"; fi
}
watch_key() { if [[ "$1" == 'check(watch): '* ]]; then printf '%s\n' "${1% *}"; else printf '%s\n' "$1"; fi; }

# alert_system_ids <alertname> -> the ids the alert's rule names in its `system` label, read off the
# alert watch's `systems: <alertname>=<id>[,<id>] ...` evidence line (its probe prints one), so an
# alert's red loads its own system's skills, not the watch's. Nothing when no line names it; an id
# that is not lowercase is dropped.
alert_system_ids() {
  sed -n 's/^systems: //p' "$TRIAGE_WATCH_STATE/$TRIAGE_ALERT_WATCH.out" 2>/dev/null | tr ' ' '\n' \
    | awk -F= -v n="$1" '$1 == n { gsub(/,/, "\n", $2); print $2 }' | grep -xE '[a-z][a-z0-9_-]*' | sort -u | paste -sd' ' -
}

# system_note <ids> <route skill> -> "; system <ids>: load fix-red and <skills>", nothing for no ids.
# The skills are the ones whose metadata.system names one of the ids (one pass over BENCH_SKILLS_DIR),
# less fix-red and the route's own skill, at most TRIAGE_SYSTEM_SKILLS of them, so the red's session
# loads fix-red plus its system's domain skills.
system_note() {
  local ids=$1 skills
  [ -n "$ids" ] || return 0
  skills=$(find -L "$BENCH_SKILLS_DIR" -mindepth 2 -maxdepth 2 -name SKILL.md -print0 2>/dev/null | sort -z \
    | xargs -0 awk -v ids=" $ids " '
        FNR == 1 { fm = 0; done = 0 }
        /^---[[:space:]]*$/ { fm++; next }
        fm == 1 && !done && /^[[:space:]]+system:/ {
          line = $0; sub(/^[[:space:]]*system:[[:space:]]*/, "", line); gsub(/[][,]/, " ", line)
          n = split(line, a, " ")
          for (i = 1; i <= n; i++) if (index(ids, " " a[i] " ")) {
            m = split(FILENAME, p, "/"); print p[m - 1]; done = 1; break }
        }' 2>/dev/null \
    | awk -v skip="${2:--}" -v max="$TRIAGE_SYSTEM_SKILLS" '$0 != "fix-red" && $0 != skip && ++c <= max' | paste -sd, - | sed 's/,/, /g')
  printf '; system %s: load fix-red%s' "$ids" "${skills:+ and $skills}"
}

# triage_shape <kind> <name>: the row a failure of that kind files, into the caller's text, with
# its date and cause as stand-ins: the shape the route table matches on.
triage_shape() {
  case "$1" in
    watch) text="$(watch_title "$2" 1767268800), expected: -" ;;
    alert) text="check(alert): $2 firing, $TRIAGE_ALERT_WATCH tripped since 2026-01-01, expected: -" ;;
    runner) text="fix(runner): $2 is FAILED: -" ;;
    unit) text="fix(unit): $2 failed: failed" ;;
    hold) text="fix(hold): $2 went red after cleanup merge -: -" ;;
    *) text= ;;
  esac
}

# triage_route <rows> -> key, text, priority, route, cause, item tags. The first TRIAGE_ROUTES line
# whose ERE matches the row decides; no match, or a route it does not know, is route "-" and cause
# "-", or for a watch check(watch):<name> hashed. The cause is that line's ERE hashed, so every row one line explains is one cause. A line with a capture group
# names one cause per value, such as one per runner or watch, and that cause is the row's kind (its
# text to the first colon; every triage_shape row has one) plus the value, not the ERE: the watch
# line lists every watch it routes, so each edit to it gave every watch a new cause, cause_tries
# counted 0 again and a red two fixes did not hold was retried past the cap
# (the old aggregate work-chain watch and runner-score, 2026-11-07). A watch whose manifest declares
# `fault:` adds the fault its evidence names (watch_fault) to that, so each fault is a cause of its own;
# one with none keeps the watch's cause.
triage_route() {
  local n ids key text pri re route skill fix tags t note hit cause extra fault
  local -A notes=()
  while IFS=$'\t' read -r key text pri; do
    hit=0 cause=- fault='' extra=
    if n=$(key_watch "$key"); then fault=$(watch_fault "$n"); fi
    triage_line "$text" && hit=1
    if [ "$hit" = 1 ]; then
      fix=${fix//#/no.}
      case "$route" in
        agent) note="fix${skill:+ with $skill}: $fix"; [ "$skill" != - ] || note="fix: $fix" ;;
        script) note="script: $fix" ;;
        human:?*) note="for the human: $fix" ;;
        alert | owned:?*) note='' ;;
        *) say "triage: $TRIAGE_ROUTES: no such route: $route"; hit=0 ;;
      esac
    fi
    if [ "$hit" = 0 ]; then
      # An unrouted watch is still queued (triage_queues), so it is a cause of its own, named as a
      # capture-group line names it, so a line added for it later keeps its tries.
      if n=$(key_watch "$key"); then cause=$(printf 'check(watch):%s%s' "$n" "${fault:+ fault:$fault}" | sha256sum | cut -c1-8); fi
      printf '%s\t%s\t%s\t-\t%s\t\n' "$key" "$text" "$pri" "$cause"
      continue
    fi
    if [[ "$text" =~ $re ]] && [ -n "${BASH_REMATCH[1]:-}" ]; then
      if [[ "$text" == *:* ]]; then re="${text%%:*}:${BASH_REMATCH[1]}"; else re+=${BASH_REMATCH[1]}; fi
    fi
    cause=$(printf '%s%s' "$re" "${fault:+ fault:$fault}" | sha256sum | cut -c1-8)
    if key_watch "$key" >/dev/null; then
      case "$route" in
        # The note opens on the agent's work, never on the human: the dispatch judge skips a row that
        # reads as the human's (policy.md agent_only; fleet_bench_routes.bats "triage: an alert, owned").
        alert) note="agent work, one ask for the human's part: $fix; own it: file that part as one agent-ask with a recommendation, and fix the rest, if any" ;;
        owned:?*) note="owned by ${route#owned:}: $fix; get that work running, or fix it here" ;;
      esac
    fi
    text+="${note:+; $note}"
    case "$route" in agent | alert | owned:?*)
      # a watch's red loads its manifest's system; an alert's its rule's `system` label, else the
      # watch's. A note is kept per ids and skill, so many alerts of one system scan the skills once.
      ids=
      if n=$(key_watch "$key"); then ids=$(watch_system_ids "$n")
      elif [[ "$key" == 'check(alert): '* ]]; then
        n=${key#'check(alert): '}; ids=$(alert_system_ids "${n%% *}")
        [ -n "$ids" ] || ids=$(watch_system_ids "$TRIAGE_ALERT_WATCH")
      fi
      if [ -n "$ids" ]; then
        [ -n "${notes[$ids|$skill]+x}" ] || notes[$ids|$skill]=$(system_note "$ids" "${skill:--}")
        text+=${notes[$ids|$skill]}
      fi ;;
    esac
    for t in ${tags:-}; do
      case "$t" in -) ;; \#*) text+=" $t" ;; *) extra+="${extra:+ }$t" ;; esac
    done
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$key" "$text" "$pri" "$route" "$cause" "$extra"
  done <<<"$1"
}

# triage_coverage -> each standing watch and each runner no TRIAGE_ROUTES line resolves, and each
# runner whose SKILL names nothing (agentctl skill --dangling), one a line.
# It builds the row each would file, so a line that stops matching the real row text counts too. A
# watch with an expiry is a bake or a one-off: it pages and goes, so it needs no line. A watch counts
# as routed only by a line that names it: each watch's fix is its own, so a generic line such as
# `check(watch): ([a-z-]+) tripped` would read every new watch as covered (penguin P4, ar-4155). An
# owned:<row> route counts too when that row is not open (triage_owned_closed): its red would be
# sent to chase a closed row (ar-2571: playground-gate-budget owned by the closed ucp-2115).
triage_coverage() {
  local f n text out key route re skill fix tags rows= routed owned=
  # Exit 1 is the answer "some are dangling"; any other failure means the check did not run, which
  # counts too, so a missing agentctl cannot read as clean.
  out=$(AGENTCTL_CONF_DIR="$LEDGER_CONF_DIR" $BENCH_SKILL_CMD 2>&1) || [ $? -eq 1 ] || out="the SKILL check failed: $out"
  [ -z "$out" ] || sed 's/^/skill /' <<<"$out"
  for f in "$TRIAGE_WATCHES"/*.yaml; do
    [ -e "$f" ] || continue
    grep -qE '^expiry: *[^n[:space:]]' "$f" && continue
    n=${f##*/} n=${n%.yaml}
    triage_shape watch "$n"
    rows+="watch $n"$'\t'"$text"$'\t-\n'
    [ "$n" = "$TRIAGE_ALERT_WATCH" ] || continue
    triage_shape alert "Alertname host"
    rows+="alert $n"$'\t'"$text"$'\t-\n'
  done
  for f in "$LEDGER_CONF_DIR"/*.conf; do
    [ -e "$f" ] || continue
    n=${f##*/} n=${n%.conf}
    triage_shape runner "$n"
    rows+="runner $n"$'\t'"$text"$'\t-\n'
  done
  [ -n "$rows" ] || return 0
  triage_shape hold ci-0
  rows+="hold"$'\t'"$text"$'\t-\n'
  routed=$(triage_route "${rows%$'\n'}")
  while IFS=$'\t' read -r key _ _ route _; do
    [ "$route" != - ] || { echo "$key"; continue; }
    [[ "$route" != owned:?* ]] || owned+="$key"$'\t'"${route#owned:}"$'\n'
    [[ "$key" == 'watch '* ]] || continue
    n=${key#watch }
    triage_shape watch "$n"
    triage_line "$text" && [[ "$re" =~ (^|[^a-z0-9_-])$n([^a-z0-9_-]|$) ]] || echo "$key"
  done <<<"$routed"
  [ -z "$owned" ] || triage_owned_closed "${owned%$'\n'}"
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
  feed=$(bench_read $BENCH_NOTES_CMD board --json "${ids[@]}" 2>/dev/null </dev/null) && jq -e '.rows | type == "array"' >/dev/null 2>&1 <<<"$feed" \
    || { awk -F'\t' '{ print $1 " owned:" $2 " unchecked: notes board --json --id cannot be read" }' <<<"$1"; return 0; }
  jq -r --arg want "$1" '.rows as $rows
    | $want | split("\n")[] | split("\t") as [$key, $id]
    | [$rows[] | select(.id == $id)] as $r | ([$r[] | .dup // empty] | first) as $dup
    | if $r == [] then "\($key) owned:\($id) is on no board here"
      elif any($r[]; .state != "done") then empty
      elif $dup != null then "\($key) owned:\($id) is closed, folded into \($dup)"
      else "\($key) owned:\($id) is closed" end' <<<"$feed"
}
