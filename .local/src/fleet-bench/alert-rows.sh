# shellcheck shell=bash
# alert-rows.sh - the aggregate alert watch's evidence read as rows: triage_alerts, alert_id and
# alert_trip. Sourced by fleet-bench, whose TRIAGE_WATCH_STATE and TRIAGE_ALERT_WATCH it reads; split
# out because fleet-bench is at its file cap (shape-grow).

# alert_id <id> <kind words> -> an alert row's id: the id, then its kind joined by "/", cut to a token a
# board title can carry; triage_alerts and alert_trip both cut a probe line with it, so the two agree.
alert_id() {
  local id=$1${2:+/${2// //}}
  printf '%s' "${id//[^A-Za-z0-9._\/-]/_}"
}

# triage_alerts -> "<alertname> TAB <id> TAB <firing start>" for each alert the aggregate watch
# (TRIAGE_ALERT_WATCH) lists in its evidence, one probe line each: the alert name, then its host or other
# label, then an optional kind (joined to the id with "/"). Nothing unless the watch is TRIP and its
# evidence names an alert. The id is cut to a token a board title can carry (alert_id); the firing start
# is the earliest `since:` line the probe printed for the row (as alert_trip reads it), empty when none,
# and dates the row's title (ar-9641).
triage_alerts() {
  local o="$TRIAGE_WATCH_STATE/$TRIAGE_ALERT_WATCH.out" name id rest a t
  local -A fired=()
  [ "$(cat "$TRIAGE_WATCH_STATE/$TRIAGE_ALERT_WATCH.state" 2>/dev/null)" = TRIP ] && [ -r "$o" ] || return 0
  # the probe's since lines read once, the earliest per row, as alert_trip reads one row's
  while read -r t name id rest; do
    [[ "$t" =~ ^[0-9]+$ ]] || continue
    a="$name $(alert_id "$id" "$rest")"
    [[ -z "${fired[$a]:-}" || "$t" -lt "${fired[$a]}" ]] && fired[$a]=$t
  done < <(sed -n 's/^since: //p' "$o")
  # the first line is the verdict, the "fleet=fix firing:" line the probe's own summary
  sed '1d; /^fleet=fix firing: /,$d' "$o" | while read -r name id rest; do
    [[ "$name" =~ ^[A-Za-z][A-Za-z0-9_]*$ && -n "$id" ]] || continue
    printf '%s\t%s\n' "$name" "$(alert_id "$id" "$rest")"
  done | sort -u | while IFS=$'\t' read -r name a; do
    printf '%s\t%s\t%s\n' "$name" "$a" "${fired[$name $a]:-}"
  done
}

# alert_trip <key> -> the epoch an alert row's alert started firing: the `since: <epoch> <row>` line the
# aggregate watch's probe prints for it (its earliest startsAt), the row cut as triage_alerts cuts it;
# nothing for any other row or a row with no since line. So an alert that cleared and fired again counts
# its tries from this firing, as a watch's trip does (ar-4064). 2026-11-30: ConvergenceDrift fired on five
# hosts at 05:05Z from a merge an hour old whose apply was queued; its tries were counted over the window,
# so earlier firings' fixes (ar-5064, ar-5861, ar-6396) spent it, and triage asked the human "what should
# the next fix do?" two hours in.
alert_trip() {
  [[ "$1" == 'check(alert): '* ]] || return 0
  local r=${1#'check(alert): '} t name id rest
  r=${r% firing}
  sed -n 's/^since: //p' "$TRIAGE_WATCH_STATE/$TRIAGE_ALERT_WATCH.out" 2>/dev/null | while read -r t name id rest; do
    [[ "$t" =~ ^[0-9]+$ && "$name" == "${r%% *}" && "$(alert_id "$id" "$rest")" == "${r#* }" ]] && echo "$t"
  done | sort -n | awk 'NR == 1'
}
