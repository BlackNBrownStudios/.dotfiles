# shellcheck shell=bash
# fleet-shepherd lib/check.sh: The check pass: the check, route and skip subcommands, receipts, skips and the routing table. The due lines, infra, ghost runs and sweep-cancel are the Rust store's (.local/src/fleet/src/shepherd/due.rs and beside it).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# check: the refresh and gate a pass starts with, shared by the runner and a fleet-lead pass.
# Exit 1 is nothing to move. Exit 2 is a document it could not refresh or read, which is not
# a quiet fleet.
cmd_check() {
  require_table
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  state_refresh "$STATE_FILE" || { echo "$NAME: could not refresh the state document" >&2; return 2; }
  shep_store blocked-sample
  shep_store infra-sample
  # Parks act on sessions, so only the runner or the lease holder takes the checkpoint.
  cmd_holds 2>/dev/null && budget_sample
  # A session waiting on CI or its landing turn parks before the close step reads it as quiet.
  cmd_holds 2>/dev/null && pr_park_sample
  # So is filing a shared red's owner: one writer of $SHARED_ITEMS.
  cmd_holds 2>/dev/null && shared_sample
  # And so is closing a session (typing its close, or closing its window once it stayed quiet after
  # one): one writer of its claim.
  cmd_holds 2>/dev/null && close_sample
  cmd_holds 2>/dev/null && takeover_sample
  local due due_rc=0
  due="$(cmd_due)" || due_rc=$?
  [ "$due_rc" = 0 ] || [ "$due_rc" = 1 ] || return "$due_rc"
  due="$(receipts <<<"$due")"
  if [ -z "$due" ]; then shepherd_settle; return 1; fi
  rm -f "$LEDGER/.settled"
  printf '%s\n' "$due"
}

# due_key <line> -> the line's identity across passes: no `unhandled:` lead, no ledger call, the
# target's window index replaced by its pane id (`hub/dotfiles:6 [%37]` -> `hub/%37`; every
# line that names a target carries the tag: nudge, escalate, overdue, limit, pace: parked), minute
# counts as Nm, and an overdue line's basis dropped: its `(project-median(274) x1.06 (n=1019))`
# moves whenever a phase closes, so a skip stored under it stopped matching. A landing line keeps its project
# alone, a critical line its target and PR.
due_key() {
  sed -E 's/^unhandled: //; s/; then: .*$//; s#^(((nudge|escalate) )?[A-Za-z]+: )([^ /]+/)[^ ]+ \[(%[0-9]+)\]#\1\4\5#
          /^pace: parked /s#([^ /,]+/)[^ ,]+ \[(%[0-9]+)\]#\1\2#g
          s/^(landing: [^ ]+) .*/\1/
          s/^(critical: [^ ]+ PR #[0-9]+) .*/\1/
          s/(, expected [0-9]+m) \(([^()]|\([^()]*\))*\)/\1/; s/[0-9]+m/Nm/g' <<<"$1"
}

# receipts: due lines in, out the ones a pass still owes. Every line a pass is given is answered
# by moving it (a mark or escalate, so it is no longer due) or by `fleet-shepherd skip`: a skipped
# line stays out while it is still due, and a line the last pass was given and left as it was
# comes back first, as `unhandled:`. That is the proof the shepherd handled what it saw. Only a
# line handed to a pass ($HANDED) can be owed: a run that starts no pass (no_pass_why) checks with
# FLEET_SHEPHERD_HAND=0, so a line it held back comes to the next pass plain. While the
# last pass is still working it may yet reach a line, so its lines come back plain and nothing is
# counted against it. A line owed FLEET_SHEPHERD_UNHANDLED_MIN after it was handed (not after it was
# first due: the debounce may hold it first) pages the human high, once: on 2026-11-04 the passes
# reported "dispatch NOOP" for 6.5h and nobody was told.
receipts() {
  local line key out="" owed="" owed_keys="" keys="" given="" rows="" now seen owe handed early=""
  touch "$DUE_LAST" "$SKIPPED" "$PAGED" "$HANDED"
  now="$(date +%s)"
  ! last_working || early=1
  expire_skips "$now"
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    key="$(due_key "$line")"
    keys+="$key"$'\n'
    grep -qxF -- "$key" <<<"$(cut -f1 "$SKIPPED")" && continue
    given+="$key"$'\n'
    seen="$(awk -F'\t' -v k="$key" '$1 == k { print $3; exit }' "$DUE_LAST")"
    owe=""
    handed="$(awk -F'\t' -v k="$key" '$1 == k { print $2; exit }' "$HANDED")"
    if [ -z "$early" ] && [ -n "$handed" ]; then
      owe=1
      owed+="unhandled: $line"$'\n'
      owed_keys+="$key"$'\n'
      if [ $(( (now - handed) / 60 )) -ge "$(unhandled_min "$line")" ] && ! grep -qxF -- "$key" "$PAGED"; then
        # A session's due line is cmd_due's "<verb> <BUCKET>: <server>/<session>:<window> ...",
        # so its target is where the page points; other lines (pace, infra) point nowhere.
        ref=""
        [[ "$line" =~ ^(nudge|escalate)\ [A-Z]+:\ ([^ /]+/[^ ]+:[0-9]+) ]] && ref="tmux:${BASH_REMATCH[2]}"
        agent-notify -p high -t shepherd ${ref:+-r "$ref"} "unhandled $(( (now - handed) / 60 ))m: ${line%%; then: *}" >/dev/null 2>&1 || true
        printf '%s\n' "$key" >> "$PAGED"
      fi
    else
      out+="$line"$'\n'
    fi
    rows+="$key"$'\t'"$(line_role "$line")"$'\t'"${seen:-$now}"$'\t'"$([ -n "$owe" ] && printf 'unhandled: ')$line"$'\n'
  done
  # a skip lasts while its line is due; once it is not, the next time it is due is a new one
  awk -F'\t' 'NR == FNR { if ($0 != "") k[$0] = 1; next } $1 in k' <(printf '%s' "$keys") "$SKIPPED" > "$SKIPPED.tmp" \
    && mv -f "$SKIPPED.tmp" "$SKIPPED"
  awk 'NR == FNR { if ($0 != "") k[$0] = 1; next } $0 in k' <(printf '%s' "$keys") "$PAGED" > "$PAGED.tmp" \
    && mv -f "$PAGED.tmp" "$PAGED"
  # what is handed stays handed while it is due; a check a pass runs hands it what it sees
  awk -F'\t' 'NR == FNR { if ($0 != "") k[$0] = 1; next } $1 in k' <(printf '%s' "$keys") "$HANDED" > "$HANDED.tmp" \
    && mv -f "$HANDED.tmp" "$HANDED"
  [ "${FLEET_SHEPHERD_HAND:-1}" = 0 ] || hand_keys "$given"
  printf '%s' "$rows" > "$DUE_LAST.tmp" && mv -f "$DUE_LAST.tmp" "$DUE_LAST"   # agent-web's Shepherd tab reads it (hub_core::boards::due); a rename, because skip reads it too
  if [ -n "$owed" ]; then
    # A line the debounce holds is waiting its turn, so that check is not one more in the streak.
    # Each owed line carries its own count, so two passes that each leave a different line are
    # no streak; only the same line left again is (2026-11-11: disjoint lines read as stuck).
    if ! no_pass_why "$owed$out" >/dev/null; then
      touch "$UNHANDLED"
      awk -F'\t' 'FILENAME == ARGV[1] { n[$1] = $2; next } $0 != "" { print $0 "\t" (n[$0] + 1) }' \
        "$UNHANDLED" <(printf '%s' "$owed_keys") > "$UNHANDLED.tmp" && mv -f "$UNHANDLED.tmp" "$UNHANDLED"
    fi
  elif [ -z "$early" ]; then
    rm -f "$UNHANDLED"
  fi
  printf '%s%s' "$owed" "$out" | sed '/^$/d'
}

# cmd_check_routed: cmd_check's lines, each followed by the skill and section that answers it, for a
# pass run by hand (a runner pass has them in its prompt). `run` takes the bare lines from cmd_check.
cmd_check_routed() {
  local out rc=0 l skill section
  require_table
  out="$(cmd_check)" || rc=$?
  while IFS= read -r l; do
    [ -n "$l" ] || continue
    printf '%s\n' "$l"
    IFS=$'\t' read -r skill section < <(line_route "$l")
    printf '  -> %s (~/.claude/skills/%s/SKILL.md), "%s"\n' "$skill" "$skill" "$section"
  done <<< "$out"
  return "$rc"
}

# last_working -> 0 when the pass running now is still at it.
last_working() {
  local id st
  { read -r id _; } 2>/dev/null < "$PASS" || id=""
  [ -n "$id" ] || return 1
  st="$(pass_status "$id")"
  [ "$st" != idle ] && [ "$st" != gone ]
}

# skip_known <key>: 0 when the key is a line due now. Anything else is refused with the nearest due
# lines, because a skip stored under a shortened or reworded line never matches the due line, which
# then comes back as unhandled (2026-11-09: a pass skipped 'overdue: lab/...-agent-58:1' and the
# next check reported agent-58 and agent-59 unhandled). The due lines are the ones the last check
# wrote to $DUE_LAST plus the lines already skipped (a skipped line is left out of .due while it is
# still due): cmd_due rebuilds them all, too slow for an interactive verb, and a pass is only ever
# handed lines a check wrote. A line that came due since is refused here and reaches the next check.
skip_known() {
  local key="$1" k n bestn=-1 near="" cnt=0 pre="" suf="" keys
  [ -n "$key" ] || { echo "fleet-shepherd: not skipped: the line is empty" >&2; return 1; }
  keys="$({ cut -f4- "$DUE_LAST" 2>/dev/null; cut -f1 "$SKIPPED" 2>/dev/null; } | while IFS= read -r k; do [ -z "$k" ] || due_key "$k"; done)"
  # exact, whole-line compare: grep would treat a multi-line key as several patterns
  KEY="$key" awk 'ENVIRON["KEY"] == $0 { f = 1 } END { exit !f }' <<<"$keys" && return 0
  if [ -z "$keys" ]; then
    echo "fleet-shepherd: not skipped: '$key' is not a due line, and the last check found nothing due" >&2
    return 1
  fi
  # an elided line ('lab/...-agent-58:1') matches a due line holding both ends of it
  if [[ "$key" == *...* ]]; then pre="${key%%...*}"; suf="${key#*...}"; fi
  while IFS= read -r k; do
    n=0
    while [ "$n" -lt "${#k}" ] && [ "$n" -lt "${#key}" ] && [ "${k:n:1}" = "${key:n:1}" ]; do n=$((n + 1)); done
    [ -z "$suf" ] || [[ "$k" != "$pre"* || "$k" != *"$suf"* ]] || n=$((n + 1000))
    if [ "$n" -gt "$bestn" ]; then bestn=$n; near="$k"; cnt=1
    elif [ "$n" -eq "$bestn" ] && [ "$cnt" -lt 5 ]; then near+="'; '$k"; cnt=$((cnt + 1)); fi
  done <<<"$keys"
  echo "fleet-shepherd: not skipped: '$key' is not a due line; nearest due: '$near'. Skip a line exactly as check printed it (exit 2, nothing stored)." >&2
  return 1
}

# expire_skips <now>: drop each skip older than FLEET_SHEPHERD_SKIP_MAX_MIN, its key from $PAGED, and from $HANDED,
# so the line comes back plain and is handed afresh; kept in $HANDED it would come back unhandled,
# aged from its first handing, and page the human high at once. The log keeps the old why.
expire_skips() {
  local cut=$(( $1 - FLEET_SHEPHERD_SKIP_MAX_MIN * 60 )) gone k why t
  gone="$(awk -F'\t' -v c="$cut" '$3 != "" && $3 < c' "$SKIPPED")"
  [ -n "$gone" ] || return 0
  awk -F'\t' -v c="$cut" '!($3 != "" && $3 < c)' "$SKIPPED" > "$SKIPPED.tmp" && mv -f "$SKIPPED.tmp" "$SKIPPED"
  awk -F'\t' 'NR == FNR { g[$1] = 1; next } !($1 in g)' <(printf '%s\n' "$gone") "$HANDED" > "$HANDED.tmp" \
    && mv -f "$HANDED.tmp" "$HANDED"
  # and from $PAGED: a line paged before its skip may page again if it is left once more
  awk -F'\t' 'NR == FNR { g[$1] = 1; next } !($0 in g)' <(printf '%s\n' "$gone") "$PAGED" > "$PAGED.tmp" \
    && mv -f "$PAGED.tmp" "$PAGED"
  while IFS=$'\t' read -r k why t; do
    cmd_log "skip expired after $(( ($1 - t) / 3600 ))h: $k (was: $why)"
  done <<<"$gone"
}

# skip <due line> <why>: answer a due line by leaving it, with the reason, until it stops being due
# or FLEET_SHEPHERD_SKIP_MAX_MIN passes (expire_skips), whichever comes first.
# It logs the skip, so a pass whose only answer was a skip did something and is not STALLED.
cmd_skip() {
  [ -n "${1:-}" ] && [ -n "${2:-}" ] || die 'usage: fleet-shepherd skip "<due line>" "<why>"'
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  skip_known "$(due_key "$1")" || exit 2
  printf '%s\t%s\t%s\n' "$(due_key "$1")" "${2//[$'\t\n']/ }" "$(date +%s)" >> "$SKIPPED"
  cmd_log "skipped: $(due_key "$1"): ${2//[$'\t\n']/ }"   # a receipt the rundown shows, like a nudge
}

# require_table: exit 2 unless the table is readable and has a default row. Called at the top level of
# every verb that routes, because a die inside a $( ) subshell would only empty the role column.
require_table() {
  [ -r "$FUNCTIONS" ] || die "no routing table at $FUNCTIONS"
  [ -n "$(lead_skill)" ] || die "routing table $FUNCTIONS has no default (*) row"
}

# line_route <due line> -> "<skill>\t<section>" of the first table row with a prefix the line starts
# with (after any `unhandled: `), ending at a word boundary (so `nudge` does not claim `nudged`); a bare *
# prefix is the default row. The line goes in by ENVIRON: awk -v would read backslashes in it.
line_route() {
  [ -r "$FUNCTIONS" ] || die "no routing table at $FUNCTIONS"
  ROUTE_LINE="${1#unhandled: }" awk -F'\t' 'BEGIN { l = ENVIRON["ROUTE_LINE"] } /^#/ || $3 == "" { next }
    { n = split($3, p, "|"); for (i = 1; i <= n; i++) {
        rest = substr(l, length(p[i]) + 1)
        if (p[i] == "*" || (index(l, p[i]) == 1 && rest !~ /^[A-Za-z0-9_-]/)) { print $2 "\t" $4; exit } } }' "$FUNCTIONS"
}

# line_role <due line> -> the skill that answers it; the default row is the lead's own.
line_role() { line_route "$1" | cut -f1; }

# lead_skill -> the skill of the default row: the one running the pass, so it is never loaded as a role.
lead_skill() { awk -F'\t' '!/^#/ && $3 ~ /(^|\|)\*($|\|)/ { print $2; exit }' "$FUNCTIONS"; }

# routes_for <due lines> -> "<skill>\t<section>", once each, for the role skills these lines need.
routes_for() {
  local lead l
  lead="$(lead_skill)"
  while IFS= read -r l; do [ -z "$l" ] || line_route "$l"; done <<< "$1" | awk -F'\t' -v lead="$lead" '$1 != lead && !seen[$0]++'
}

# roles_for <routes_for output> -> the role skills a pass needs, so a headless pass loads only those.
roles_for() {
  local r
  r="$(cut -f1 <<<"$1" | sort -u -r | paste -sd, - | sed 's/,/, /g')"
  printf '%s\n' "${r:-none}"
}

# route_block <routes_for output> -> where to read for each role: the skill's path and the section. A headless
# pass lists no unlisted skill (`paths:`), so the path is what it opens.
route_block() {
  awk -F'\t' '{ printf "  %s: ~/.claude/skills/%s/SKILL.md, \"%s\"\n", $1, $1, $2 }' <<<"$1"
}

# unhandled_min <line> -> minutes a handed line may go unanswered before it pages.
unhandled_min() {
  if grep -qE -- "$FLEET_SHEPHERD_URGENT_RE" <<<"$1"; then echo "$FLEET_SHEPHERD_UNHANDLED_MIN"
  else echo $(( FLEET_SHEPHERD_UNHANDLED_MIN + FLEET_SHEPHERD_DEBOUNCE_MIN )); fi
}
