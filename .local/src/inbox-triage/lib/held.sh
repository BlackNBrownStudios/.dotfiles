# shellcheck shell=bash
# held.sh - what a sweep holds and what a later sweep skips: the board's daily quota
# (intake.daily_cap), which holds a line in its inbox and never demotes it (ar-6777), and the
# chain event log's seen map. Sourced by agentctl-inbox-triage, whose note, say and RECORD it uses,
# and agentctl-inbox-plan (cap_blocked); both set REASONS_TSV.

# admission_exempt <id>: exit 0 when that row of admission.json (QUEUE.md "Admission") exists and is active.
# The table's one reader is the fleet crate (src/queue/admission.rs), reached as `agent-queue store`.
# Exit 1 is the table's own no; any other exit (no built binary, a usage error) says so on stderr and
# still reads as no exemption, which tightens, never loosens.
admission_exempt() {
  local rc=0 bin; bin="$(dirname "${BASH_SOURCE[0]}")/../../../bin/agent-queue"
  "$bin" store admission-exempt "$1" || rc=$?
  [ "$rc" -le 1 ] || echo "admission_exempt: $bin store admission-exempt $1 exited $rc (is the fleet crate built? lib/crate-links.sh)" >&2
  return "$rc"
}

declare -gA HELD_LINES=()   # the lines counted held this sweep, by from, TAB, text (held_count); sweep resets it

# held_count <from> <text>: one line counted held once a sweep, whichever pass or sweep step finds it,
# so identical lines of one inbox count once.
held_count() {
  local k="$1"$'\t'"$2"
  [ -z "${HELD_LINES[$k]:-}" ] || return 0
  HELD_LINES[$k]=1; HELD=$((HELD + 1))
}

# hold <from> <text> <why>: a line a daily quota holds stays in its inbox, recorded `left` as
# `held: <why>` and counted in left and held alike (a line held in an earlier sweep is counted held only: held_waiting). <why> starts `cap <board>:`, which pass reads to skip the line
# while that board has no room and ask it again once it has (QUEUE.md "Admission").
hold() { held_count "$1" "$2"; HELD_WHY="held: $3"; left "$1" "$2" "$HELD_WHY"; }

# held_waiting <lines json> <record_seen's json>: counts held (held_count) each of the sweep's lines
# (objects with from and text) that a daily quota held in an earlier sweep and still holds (its held
# map). They are not asked again while the board has no room, so the fresh filter skips them and the
# sweep would report `left 0, held 0` over a full inbox (ar-8223); pass calls this before that filter.
held_waiting() {
  local from text out r=0
  out="$(mktemp)" || return 1   # a file, since a command substitution drops the NUL record ends
  jq -j --slurpfile rec <(printf '%s' "$2") '($rec[0].held // {}) as $held | .[] | select($held[.from + "\t" + .text])
    | .from, "\u001f", .text, "\u0000"' <<<"$1" >"$out" || { say "the held lines did not read"; r=1; }
  while IFS=$'\x1f' read -r -d '' from text; do
    held_count "$from" "$text"
  done <"$out"
  rm -f -- "$out"; return "$r"
}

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
# daily cap counts: not the person's words (`--want human`; a machine channel, `--want outbox` or
# `ask`, is no one's want and counts, MACHINE_WANTS in notes-cli shape.rs), not a dup (--dup, it
# joins an open row and files none), not work already on the board (a queue session's plan phase or
# story row, whose outbox line notes tagged #origin/plan or #origin/agent-queue, or a landed epic's
# verify row or gap, tagged #origin/verify, while its admission row notes-cap-plan, notes-cap-story or
# notes-cap-verify is active, the rows notes' followup_refusal reads too; notes still holds a verify
# line on a paused board), and on the agent board. A red (#origin/red) counts like any row.
agent_new() {
  local text="$1" a prev=''; shift
  for a in "$@"; do
    [ "$a" != --dup ] || return 1
    case "$prev:$a" in --want:outbox | --want:ask) ;; --want:*) return 1 ;; esac
    prev="$a"
  done
  if [[ "$text" =~ (^|[[:space:]])#origin/(plan|agent-queue|verify)([[:space:]]|$) ]]; then
    local row=notes-cap-story
    case "${BASH_REMATCH[2]}" in plan) row=notes-cap-plan ;; verify) row=notes-cap-verify ;; esac
    ! admission_exempt "$row" || return 1
  fi
  [[ " $* ${text} " == *" --lane agent "* || " ${text} " == *" #agent "* ]]
}

# reason_priority <slug>: the priority the reason gives in REASONS_TSV (the sourcing script sets
# it), or nothing for a slug the list does not have.
reason_priority() { awk -F'\t' -v s="$1" '$1 == s && $1 !~ /^#/ { print $2; exit }' "$REASONS_TSV"; }

# urgent_rows <text> [<row>...]: whether every new row of a filing (its <row>s, or <text> when it
# names none) carries a `#why/` reason at level urgent, while the admission row notes-cap-urgent is
# active: a fault happening now passes the daily cap (QUEUE.md "Admission"), so triage's file_routed
# sends it to notes and the planner's cap_blocked plans it. quick-fault is urgent in the list but
# only a verify pass gives it, so it passes nothing (RANKED in notes-cli gate.rs urgent_in, which
# decides; a row notes still refuses exits 6 and file_routed's second cap check holds it). The rows
# still count toward the day (CAP_TAKEN), as notes counts them.
urgent_rows() {
  local text="$1" r slug; shift
  [ "$#" -gt 0 ] || set -- "$text"
  admission_exempt notes-cap-urgent || return 1
  for r in "$@"; do
    [[ " $r " =~ [[:space:]]#why/([A-Za-z0-9_-]+)([^A-Za-z0-9_/-]|$) ]] || return 1
    slug="${BASH_REMATCH[1],,}"
    [ "$slug" != quick-fault ] && [ "$(reason_priority "$slug" 2>/dev/null)" = urgent ] || return 1
  done
}

# record_seen <script>...: the chain event log read for pass, {seen, near, held}. seen: the lines left or
# refused, by where they waited and their words. A line the model left before any <script> last changed
# is asked once more, so a better router reaches what an older one passed over; a refusal is the
# CLI's, so it holds until the words change; a line the daily cap held (`held: cap <board>:`)
# waits while that board has no room (read by cap_load before this) and is asked again once it has,
# whenever the script changed. A line left for the planner (`plan: `, leave_for_plan) is the
# planner's until it plans the line (a later `planned` record of the same words), so no sweep asks
# it again; the same words typed again after that are new. held: the seen lines whose newest record
# is a cap hold the board still has no room for. near: for an outbox line asked
# again, the projects the lines written beside it were filed to (they left the outbox with their
# rows), from its newest left record that names them.
record_seen() {
  local since f none='{"seen": {}, "near": {}, "held": {}}'
  since="$(for f in "$@"; do stat -c %Y "$(readlink -f "$f")" 2>/dev/null; done | sort -n | tail -1)"; since="${since:-0}"
  [ -s "$RECORD" ] || { echo "$none"; return 0; }
  # shellcheck disable=SC2016 # jq source, not shell
  jq -cn --argjson since "$since" --argjson rooms "${CAP_ROOMS:-null}" "$JQ_EPOCH"'
    def full: (.why // "") as $w
      | ($w | capture("^held: cap (?<p>[^:]+): no room today for (?<n>[0-9]+) ")?) as $h
      | $h != null and $rooms != null and (($rooms.room[$h.p] // $rooms.cap // 1) < ($h.n | tonumber));
    [inputs | select((.action == "refused" or .action == "left" or .action == "planned") and (.text | type) == "string")] as $r
    | {seen: ([$r[] | if .action == "planned" then {key: ((.from // "") + "\t" + .text), value: false}
               else select(.action == "refused" or (if (.why // "" | startswith("held: ")) then full elif (.why // "" | startswith("plan: ")) then true else ((.ts | epoch) // 0) >= $since end))
               | {key: ((.from // "") + "\t" + .text), value: true} end] | from_entries | with_entries(select(.value))),
       near: ([$r[] | select(.action == "left" and .from == "outbox" and (.near | type) == "string" and .near != "")
               | {key: .text, value: (.near | split(",") | map(select(. != "")))}] | from_entries),
       held: ([$r[] | {key: ((.from // "") + "\t" + .text),
                       value: (.action == "left" and (.why // "" | startswith("held: cap ")) and full)}] | from_entries | with_entries(select(.value)))}' "$RECORD" \
    || { say "the chain event log did not parse; every line is asked as new"; echo "$none"; }
}
