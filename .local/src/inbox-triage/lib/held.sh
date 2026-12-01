# shellcheck shell=bash
# held.sh - what a sweep holds and what a later sweep skips: the daily quotas (the board's
# intake_daily_cap and the door's allowance), which hold a line in its inbox and never demote it
# (ar-6777), and the ingest record's seen map. Sourced by agentctl-inbox-triage, whose note, say,
# RECORD and door-allowance.sh it uses.

# hold <from> <text> <why>: a line a daily quota holds stays in its inbox, recorded `left` as
# `held: <why>` and counted in left and held alike. <why> starts `cap <board>:` or `door <door>:`, which pass reads to skip the line
# while that quota has no room and ask it again once it has (QUEUE.md "Admission").
hold() { HELD=$((HELD + 1)); HELD_WHY="held: $3"; left "$1" "$2" "$HELD_WHY"; }

# cap_load: every board's room under the daily cap today (`notes ingest cap`), read into CAP_ROOMS
# as {cap, room: {board: n}}; a board with no line has the whole cap. Unread, CAP_ROOMS is empty
# and no board is held from here (the CLI's exit 6 still holds a row).
cap_load() {
  CAP_TAKEN=()
  CAP_ROOMS="$(notes ingest cap --days 1 --json 2>/dev/null \
    | jq -cs 'select(length > 0) | {cap: .[0].cap, room: (map({key: .project, value: ([.cap - .admitted, 0] | max)}) | from_entries)}' 2>/dev/null)" \
    || CAP_ROOMS=""
}

# cap_room <board>: the new agent rows <board> may still take today, less those this pass filed;
# nothing when the cap was not read.
cap_room() {
  local r
  [ -n "$CAP_ROOMS" ] || return 0
  r="$(jq -r --arg p "$1" '.room[$p] // .cap // empty' <<<"$CAP_ROOMS")"
  [ -n "$r" ] || return 0
  r=$((r - ${CAP_TAKEN[$1]:-0})); echo $((r < 0 ? 0 : r))
}

# cap_full <board> <rows>: whether <board> has no room today for <rows> new agent rows.
cap_full() { local r; r="$(cap_room "$1")"; [ -n "$r" ] && [ "$r" -lt "$2" ]; }

# agent_new <text> <file args>...: whether this filing writes new agent rows, the rows the board's
# daily cap and the door's allowance count: not the person's words (--want), not a dup (--dup, it
# joins an open row and files none), not work already on the board (a queue session's plan phase or
# story row, whose outbox line notes tagged #origin/plan or #origin/agent-queue; notes passes it by
# the cap too, followup_refusal), and on the agent board.
agent_new() {
  local text="$1" a; shift
  for a in "$@"; do [ "$a" = --want ] || [ "$a" = --dup ] && return 1; done
  [[ ! "$text" =~ (^|[[:space:]])#origin/(plan|agent-queue)([[:space:]]|$) ]] || return 1
  [[ " $* ${text} " == *" --lane agent "* || " ${text} " == *" #agent "* ]]
}

# door_held <text> <file args>...: whether this routed line is over the door's allowance and so is
# held in its inbox, no board row. Never held: what agent_new leaves out, a row with an urgent #why
# (the board cap still holds it), or a door whose record was not read (the board cap still holds).
door_held() {
  local text="$1"; shift
  [ -n "$DOOR_ALLOWANCE" ] && agent_new "$text" "$@" || return 1
  ! grep -qiE "$(door_urgent_re "$REASONS_TSV")" <<<"$text" || return 1
  [ "$(door_room)" = 0 ]
}

# record_seen <script>...: the ingest record read for pass, {seen, near}. seen: the lines left or
# refused, by where they waited and their words. A line the model left before any <script> last changed
# is asked once more, so a better router reaches what an older one passed over; a refusal is the
# CLI's, so it holds until the words change; a line a daily quota held (`held: cap <board>:` or
# `held: door <door>:`) waits while that quota has no room (read by cap_load and door_load before
# this) and is asked again once it has, whenever the script changed. near: for an outbox line asked
# again, the projects the lines written beside it were filed to (they left the outbox with their
# rows), from its newest left record that names them.
record_seen() {
  local since f none='{"seen": {}, "near": {}}'
  since="$(for f in "$@"; do stat -c %Y "$(readlink -f "$f")" 2>/dev/null; done | sort -n | tail -1)"; since="${since:-0}"
  [ -s "$RECORD" ] || { echo "$none"; return 0; }
  # shellcheck disable=SC2016 # jq source, not shell
  jq -cn --argjson since "$since" --argjson rooms "${CAP_ROOMS:-null}" --arg door "$(door_room)" '
    def full: (.why // "") as $w
      | if ($w | startswith("held: door ")) then $door == "0"
        else ($w | capture("^held: cap (?<p>[^:]+): no room today for (?<n>[0-9]+) ")?) as $h
          | $h != null and $rooms != null and (($rooms.room[$h.p] // $rooms.cap // 1) < ($h.n | tonumber)) end;
    def epoch: (.ts // "") as $t | try (
      ($t[0:19] + "Z" | fromdateiso8601)
      - (($t | capture("(?<s>[+-])(?<h>[0-9]{2}):(?<m>[0-9]{2})$")? // {s: "+", h: "0", m: "0"})
         | (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60))) catch 0;
    [inputs | select((.action == "refused" or .action == "left") and (.text | type) == "string")] as $r
    | {seen: ([$r[] | select(.action == "refused" or (if (.why // "" | startswith("held: ")) then full else epoch >= $since end))
               | {key: ((.from // "") + "\t" + .text), value: true}] | from_entries),
       near: ([$r[] | select(.action == "left" and .from == "outbox" and (.near | type) == "string" and .near != "")
               | {key: .text, value: (.near | split(",") | map(select(. != "")))}] | from_entries)}' "$RECORD" \
    || { say "the ingest record did not parse; every line is asked as new"; echo "$none"; }
}
