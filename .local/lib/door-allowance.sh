# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather than a shebang.
#
# door-allowance.sh: how many new agent rows a door (the writer name on the notes ingest record:
# inbox-triage, inbox-plan) may put on the boards in a local day. The board cap (`intake_daily_cap`,
# notes-cli gate.rs) counts per board, so it neither follows a door's ship rate nor stops one door
# taking a board's whole day. This is the one rule for the per-door number, read by both filing
# points, never a number in each script:
#
#   allowance = max(DOOR_ALLOWANCE_MIN, ceil(shipped_7d / 7 x DOOR_HEADROOM_PCT / 100))
#
# shipped_7d is the rows the door ever filed that a `merged` or `done` event closed in the last 7
# local days. A door whose rows ship gets more room; one whose rows do not is held to the floor.
# The tuning is data: set either variable in the runner's conf (agents/<name>.conf).
#
#   door_load <door> <record>   reads the record once a pass; sets DOOR_TAKEN, DOOR_SHIPPED, DOOR_ALLOWANCE
#   door_room                   prints how many more rows today's allowance holds (0 when spent)
#   door_reason                 the sentence a held row logs
#   door_urgent_re <tsv>        the `#why/` words that are never held (an urgent reason, a firing alert)
#
# A record that cannot be read leaves DOOR_ALLOWANCE empty and door_room prints nothing: no limit
# from here, and the board cap still holds.

: "${DOOR_HEADROOM_PCT:=150}"   # rows a door may file per row it ships, in percent: 150 = one and a half
: "${DOOR_ALLOWANCE_MIN:=6}"    # the daily floor, so a door with nothing shipped yet can still start

DOOR_NAME=""; DOOR_TAKEN=0; DOOR_SHIPPED=0; DOOR_ALLOWANCE=""

door_load() {
  local door="$1" rec="${2:-}" out
  DOOR_NAME="$door"; DOOR_TAKEN=0; DOOR_SHIPPED=0; DOOR_ALLOWANCE=""
  [ -r "$rec" ] || return 1
  # shellcheck disable=SC2016 # jq source, not shell
  out="$(jq -Rrn --arg door "$door" --arg today "$(date +%F)" --arg cut "$(date -d '7 days ago' +%F)" '
    reduce (inputs | fromjson? | objects) as $e ({ship: {}, rows: {}, taken: 0};
      ($e.ts // "")[0:10] as $d
      | if ($e.action == "merged" or $e.action == "done") and $d >= $cut and $e.id != null then .ship[$e.id] = true
        elif $e.by == $door and ($e.action == "filed" or $e.action == "added") and $e.lane == "agent" and $e.id != null
          then .rows[$e.id] = true | (if $d == $today then .taken += 1 else . end)
        else . end)
    | . as $s | "\($s.taken) \([$s.rows | keys[] | select($s.ship[.])] | length)"' "$rec" 2>/dev/null)" || return 1
  read -r DOOR_TAKEN DOOR_SHIPPED <<<"$out"
  [[ "$DOOR_TAKEN" =~ ^[0-9]+$ && "$DOOR_SHIPPED" =~ ^[0-9]+$ ]] || { DOOR_TAKEN=0; DOOR_SHIPPED=0; return 1; }
  DOOR_ALLOWANCE=$(( (DOOR_SHIPPED * DOOR_HEADROOM_PCT + 699) / 700 ))
  [ "$DOOR_ALLOWANCE" -ge "$DOOR_ALLOWANCE_MIN" ] || DOOR_ALLOWANCE="$DOOR_ALLOWANCE_MIN"
}

door_room() {
  [ -n "$DOOR_ALLOWANCE" ] || return 0
  if [ "$DOOR_TAKEN" -ge "$DOOR_ALLOWANCE" ]; then echo 0; else echo $((DOOR_ALLOWANCE - DOOR_TAKEN)); fi
}

door_reason() {
  printf '%s allowance %s a day (%s shipped in 7 days x %s%%, floor %s), %s taken today' \
    "$DOOR_NAME" "$DOOR_ALLOWANCE" "$DOOR_SHIPPED" "$DOOR_HEADROOM_PCT" "$DOOR_ALLOWANCE_MIN" "$DOOR_TAKEN"
}

# door_urgent_re <priority-reasons.tsv>: an ERE for the `#why/<slug>` words a row carries when its
# reason is urgent, or a firing alert: the rows the board cap never holds, so this never does.
door_urgent_re() {
  local slugs
  slugs="$(awk -F'\t' '$1 !~ /^#/ && $2 == "urgent" {print $1}' "$1" 2>/dev/null; echo firing-alert)"
  printf '(^|[[:space:]])#why/(%s)([[:space:]]|$)' "$(sort -u <<<"$slugs" | paste -sd'|')"
}
