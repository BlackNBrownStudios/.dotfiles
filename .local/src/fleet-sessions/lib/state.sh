# shellcheck shell=bash
# fleet-sessions lib/state.sh: The state document and everything over it: tick, write_state, json_rows, sessions_prom, the mark, escalate, nudged and label subcommands, and the list, explain and close views.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# fact_key <fact> -> what "the same fact" means. A DONE fact is one fact for as long as the session
# is DONE: its tail (the queued phases, "no plan file", the merged PR list) shrinks as its queue
# items start, and each change drew a fresh wind-down nudge to the same session (2026-11-07:
# dotfiles-agent-6 got three, from three passes). Whether the nudge moved it is the escalation's
# question, not a reason to send it again. A NEEDS fact is what the human owes, so it drops the
# branch and head: a session holding an ask that switched branch or pushed paged again (ar-233). A
# LANDED fact is the same: its "next phase: queued:<slugs>" tail shrinks as the items start (ar-1576).
# A NIGHTLY fact drops pr_stuck's newest run id, which every new PR the workflow fails to start on moves
# (ar-9632): the red is one fact until it clears.
fact_key() {
  case "$1" in
    DONE\ *) echo DONE ;;
    LANDED\ *) echo LANDED ;;
    NEEDS\ *) printf '%s\n' "${1%% @*}" ;;
    NIGHTLY\ *) sed -E 's/(\([0-9]+ branches), newest run [0-9]+\)/\1)/g' <<<"$1" ;;
    *) printf '%s\n' "$1" ;;
  esac
}

# nudged <sid> <fact> -> exit 0 when this fact was already nudged for this session.
nudged() { [ "$(fact_key "$(sed -n 's/^fact: //p' "$LEDGER/$1" 2>/dev/null)")" = "$(fact_key "$2")" ]; }

# escalated <sid> <fact> -> exit 0 when this fact is already on the human's list.
escalated() { [ "$(fact_key "$(sed -n 's/^escalated: //p' "$LEDGER/$1" 2>/dev/null)")" = "$(fact_key "$2")" ]; }

# ledger_write <sid> <key> <fact>: set one key, keep the other. A new nudge clears an escalation,
# except a NEEDS one: the ask is still waiting while the session works on, so an overdue nudge to it
# keeps the page sent once; release_left drops it when the session leaves NEEDS.
ledger_write() {
  local sid="$1" key="$2" fact="$3" tmp keep=""
  case "$sid" in ''|*/*|.|..) echo "fleet-sessions: bad session id" >&2; return 2 ;; esac
  mkdir -p "$LEDGER"
  case "$key" in
    escalated) keep="$(grep '^fact: ' "$LEDGER/$sid" 2>/dev/null)" || true ;;
    fact)      keep="$(grep '^escalated: NEEDS ' "$LEDGER/$sid" 2>/dev/null)" || true ;;
  esac
  tmp="$(mktemp "$LEDGER/.$sid.XXXXXX")" || return 1
  { [ -n "$keep" ] && echo "$keep"; printf '%s: %s\nat: %s\n' "$key" "$fact" "$(date -Iseconds)"; } > "$tmp" \
    && mv "$tmp" "$LEDGER/$sid"
}

# A line is a claim, taken before the message goes out, so `at` is the claim's time. A close nothing
# was typed into is given back (mark --release), which appends a close-released line for it.
# nudge_log <sid> <nudge|close|close-released> <fact>: append one line, with the row's target, project
# and bucket from the latest state document (null for a row it no longer lists, or an unreadable one).
# Called under mark.lock. A failed append is reported and leaves the claim standing: the message
# still goes out.
nudge_log() {
  local row
  row="$(jq -c --arg s "$1" '[(.sessions // [])[] | select(.session_id == $s)][0] // {}
    | {target, project, bucket}' "$STATE_FILE" 2>/dev/null)" || row=""
  [ -n "$row" ] || row='{"target":null,"project":null,"bucket":null}'
  jq -nc --arg at "$(date -Iseconds)" --arg sid "$1" --arg kind "$2" --arg fact "$3" --slurpfile row <(printf '%s\n' "$row") \
    '{at: $at, sid: $sid, kind: $kind, fact: (if $fact == "" then null else $fact end)} + $row[0]' >> "$NUDGES" \
    || echo "fleet-sessions: could not append the $2 for $1 to $NUDGES" >&2
}

mark() {
  if [ "${1:-}" = --close ]; then
    case "${2:-}" in ''|*/*|.|..) echo "fleet-sessions: bad session id" >&2; return 2 ;; esac
    mkdir -p "$CLOSED"
    ( flock 8
      [ ! -e "$CLOSED/$2" ] || { echo "fleet-sessions: $2 already sent its close nudge" >&2; exit 1; }
      : > "$CLOSED/$2" && nudge_log "$2" close "" ) 8>"$LEDGER/mark.lock"
    return
  fi
  if [ "${1:-}" = --release ]; then
    case "${2:-}" in ''|*/*|.|..) echo "fleet-sessions: bad session id" >&2; return 2 ;; esac
    [ -e "$CLOSED/$2" ] || return 0
    ( flock 8; rm -f "$CLOSED/$2" && nudge_log "$2" close-released "" ) 8>"$LEDGER/mark.lock"
    return
  fi
  [ $# -ge 2 ] || { echo "usage: fleet-sessions mark <sid> <fact>" >&2; return 2; }
  case "$1" in ''|*/*|.|..) echo "fleet-sessions: bad session id" >&2; return 2 ;; esac
  mkdir -p "$LEDGER"
  (
    flock 8
    nudged "$1" "$2" && { echo "fleet-sessions: $1 already nudged for this fact" >&2; exit 1; }
    ledger_write "$1" fact "$2" || exit 1
    nudge_log "$1" nudge "$2"
  ) 8>"$LEDGER/mark.lock"
}

# release_left <rows>: a session that left NEEDS drops its NEEDS escalation, so its next ask or
# dialog pages once. Its NEEDS nudge stays: a session the nudge woke flips WORKING and back, and the
# same ask is nudged once (fleet-shepherd needs_nudge); any later nudge replaces it. A session that left DONE keeps its entry, and its close claim in $CLOSED is
# never released: one typed close per session.
release_left() {
  local b sid _
  while IFS=$'\t' read -r b _ sid _; do
    [ -n "$sid" ] && [ -f "$LEDGER/$sid" ] || continue
    if [ "$b" != NEEDS ] && grep -q '^escalated: NEEDS ' "$LEDGER/$sid"; then sed -i '/^escalated: NEEDS /d' "$LEDGER/$sid"; fi
  done <<<"$1"
}

escalate() {
  [ $# -ge 2 ] || { echo "usage: fleet-sessions escalate <sid> <fact>" >&2; return 2; }
  ledger_write "$1" escalated "$2" && finding_paged "$1" "$2"
}

# finding_paged <sid> <key>: a fleet-bench finding (sid finding-*, key "<fact> <class>") that went to
# the human is a page on that finding's episode, so `fleet-bench loop` can tell a page from an act.
# Best effort: a bench that cannot record leaves the escalation standing.
finding_paged() {
  [[ "$1" == finding-* && "$2" == *" human" ]] || return 0
  "${FLEET_BENCH:-fleet-bench}" respond "${2% human}" shepherd paged >/dev/null 2>&1 || true
}

# labels_of <sid> -> the session's labels, comma-joined in the order set, or "-".
labels_of() {
  local l
  l="$(paste -sd, "$LABELS/$1" 2>/dev/null)"
  echo "${l:--}"
}

# resolve_sid <who> -> a session id: `self` is the live session in this tmux pane (its row's
# pane, <server>/$TMUX_PANE); anything else matches a live session's id, target (lab/s1:1), tmux
# target (s1:1) or tmux session (s1), else the one live id it starts, 8 characters or more (the short
# id the list views print: `label a34ec339` matched nothing on 2026-11-30). Not $CLAUDE_CODE_SESSION_ID inside tmux: it can differ from the
# transcript id the row carries, and a label filed under it lands on no row (hub/dotfiles:3,
# 2026-11-20, ar-4148). A pane no row holds (a run-shell or popup pane) falls back to the env id only
# when a live row carries it. Outside tmux there is no pane, so the env id is the only identity.
resolve_sid() {
  local who="$1" pane=""
  if [ "$who" = self ]; then
    if [ -z "${TMUX:-}" ] || [ -z "${TMUX_PANE:-}" ]; then
      [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] || { echo "fleet-sessions: self needs a tmux pane or CLAUDE_CODE_SESSION_ID" >&2; return 2; }
      echo "$CLAUDE_CODE_SESSION_ID"; return
    fi
    pane="$(basename "${TMUX%%,*}")/$TMUX_PANE"
  fi
  local sid
  sid="$("${AGENT_PANEL:-agent-panel}" list --json 2>/dev/null | jq -rn --arg w "$who" --arg p "$pane" --arg env "${CLAUDE_CODE_SESSION_ID:-}" '
    [inputs] as $r
    | if $p != "" then ([$r[] | select(.pane == $p)] | if length > 0 then . else [$r[] | select($env != "" and .session_id == $env)] end)
      else [$r[] | select(.session_id == $w or .target == $w or (.target | sub("^[^/]*/"; "")) == $w
             or (.target | sub("^[^/]*/"; "") | sub(":[^:]*$"; "")) == $w)]
        | if length > 0 or ($w | length) < 8 then .
          else [$r[] | select(.session_id | startswith($w))]
            | if length > 1 then [{session_id: "ambiguous:\(length)"}] else . end end end
      | map(.session_id) | .[:1][]')"
  [ -n "$sid" ] || { echo "fleet-sessions: no live session matches '${pane:-$who}'" >&2; return 2; }
  [[ "$sid" != ambiguous:* ]] || { echo "fleet-sessions: '$who' starts ${sid#ambiguous:} live session ids; give more of it" >&2; return 2; }
  echo "$sid"
}

# prune_labels <cells file>: the tick's label sweep. A session with a row has its label file touched,
# so the file's mtime is when a tick last saw it; a file unseen FLEET_LABEL_GRACE_H (24h) is removed.
# The grace, not one pass, decides: a reboot or tmux restart reads no rows until the restore brings
# the same session ids back, and a partial read drops rows no source reports blind, and neither may
# take a `manual` hold. Without it, a gone session's labels sat in $LABELS for good (ar-4148).
prune_labels() {
  local f m cut
  cut=$(( $(date +%s) - ${FLEET_LABEL_GRACE_H:-24} * 3600 ))
  for f in "$LABELS"/*; do
    [ -f "$f" ] || continue
    if awk -F'\t' -v s="${f##*/}" '$1 == s { found = 1; exit } END { exit !found }' "$1"; then
      touch -c "$f"; continue
    fi
    m="$(stat -c %Y "$f" 2>/dev/null)" || continue
    [ "$m" -ge "$cut" ] || rm -f "$f"
  done
}

# label <who> [+name|-name|^name ...]: add, remove or flip labels, then print the session's labels.
# ^name lets a key binding (agent-panel ctrl-t) flip one without reading it first. `manual` is the
# human's and never expires, so the literal `label self` may not add it: a session held open on the
# human's order takes `stay`, which expires once quiet FLEET_CHAT_CLOSE_H (ar-4124). The check is on the
# word `self`, the form every skill gives a session; it stops a stale instruction, not a session that
# names its own target on purpose.
label() {
  local who="${1:-}" sid op name tmp add
  [ -n "$who" ] || { echo "usage: fleet-sessions label <who> [+name|-name|^name ...]" >&2; return 2; }
  if [ "$who" = self ]; then
    for op in "${@:2}"; do
      case "$op" in +manual|^manual)
        echo "fleet-sessions: manual is the human's label; a session held open on the human's order takes +stay" >&2; return 2 ;;
      esac
    done
  fi
  sid="$(resolve_sid "$who")" || return 2
  case "$sid" in ''|*/*|.|..) echo "fleet-sessions: bad session id" >&2; return 2 ;; esac
  shift
  mkdir -p "$LABELS"
  for op in "$@"; do
    name="${op#[+^-]}"
    if [ "$name" = "$op" ] || ! [[ "$name" =~ ^[A-Za-z0-9][A-Za-z0-9:._-]*$ ]]; then
      echo "fleet-sessions: label ops are +name, -name or ^name ([A-Za-z0-9:._-]), got '$op'" >&2; return 2
    fi
    add=0
    case "${op:0:1}" in
      +) add=1 ;;
      ^) grep -qxF -- "$name" "$LABELS/$sid" 2>/dev/null || add=1 ;;
    esac
    tmp="$(mktemp "$LABELS/.$sid.XXXXXX")" || return 1
    { grep -vxF -- "$name" "$LABELS/$sid" 2>/dev/null; [ "$add" = 1 ] && echo "$name"; } > "$tmp"
    if [ -s "$tmp" ]; then mv "$tmp" "$LABELS/$sid"; else rm -f "$tmp" "$LABELS/$sid"; fi
  done
  [ $# -gt 0 ] && tmux_labels "$sid"
  labels_of "$sid"
}

# tmux_project <state document>: per server, set both options on every session's window and clear
# them from windows that no longer hold one (a claude that exited in a pane that stayed). One tmux
# call per server; a server it cannot reach is skipped and the next tick tries again.
tmux_project() {
  local want srv have t st lb
  local -a cmd
  want="$(jq -r '.sessions[] | select(.target | test("^[^/]+/[^:]+:"))
    | [.target, .bucket, ((.labels // []) | join(","))] | @tsv' "$1" 2>/dev/null)" || return 0
  for srv in $( { tmux_servers_all
                  [ -n "$want" ] && cut -d/ -f1 <<<"$want"; } | sort -u); do
    have="$(tmux -L "$srv" list-windows -a -f '#{@fleet_stage}' -F '#{session_name}:#{window_index}' 2>/dev/null)" || continue
    cmd=()
    while IFS=$'\t' read -r t st lb; do
      [ -n "$t" ] && [ "${t%%/*}" = "$srv" ] || continue
      t="${t#*/}"
      have="$(grep -vxF -- "$t" <<<"$have")"
      cmd+=(set-option -wq -t "=$t" @fleet_stage "$st" \;)
      if [ -n "$lb" ]; then cmd+=(set-option -wq -t "=$t" @fleet_labels "$lb" \;)
      else cmd+=(set-option -wqu -t "=$t" @fleet_labels \;); fi
    done <<<"$want"
    while IFS= read -r t; do
      [ -n "$t" ] && cmd+=(set-option -wqu -t "=$t" @fleet_stage \; set-option -wqu -t "=$t" @fleet_labels \;)
    done <<<"$have"
    [ ${#cmd[@]} -gt 0 ] || continue
    unset 'cmd[-1]'
    tmux -L "$srv" "${cmd[@]}" >/dev/null 2>&1 || echo "fleet-sessions: tmux projection on $srv failed" >&2
  done
}

# tmux_labels <sid>: put one session's labels on its window now, so a change made from agent-panel
# shows on its relaunch instead of at the next tick. The target comes from the state document; a
# session too new to be in it gets its labels at the next tick.
tmux_labels() {
  local t l
  t="$(jq -r --arg s "$1" 'first(.sessions[] | select(.session_id == $s) | .target)' "$STATE_FILE" 2>/dev/null)"
  [[ "$t" == */*:* ]] || return 0
  l="$(paste -sd, "$LABELS/$1" 2>/dev/null)" || l=""
  if [ -n "$l" ]; then tmux -L "${t%%/*}" set-option -wq -t "=${t#*/}" @fleet_labels "$l" >/dev/null 2>&1
  else tmux -L "${t%%/*}" set-option -wqu -t "=${t#*/}" @fleet_labels >/dev/null 2>&1; fi
  return 0
}

# --- tick: the stage cells and their changes -------------------------------------------------------------
# eta_cells -> "sid <TAB> eta <TAB> epoch" for each session fleet-bench has an estimate for: the expected
# finish (HH:MM today, else "Thu HH:MM") and its basis, short: "<word>-median(N)" as its first
# letter and N ("21:30 s3" is the session's own median over 3 phases, "p16" the project's), its
# calibration suffix dropped, anything else as it is. fleet-bench reads only its own files, so one call per tick is cheap; how
# it estimates is its business (the fleet-bench skill), the board only shows the answer. [raw file] keeps
# the bench's own lines for overdue_of, and a failed read is named unreadable there.
eta_cells() {
  local raw
  raw="$("${FLEET_BENCH:-fleet-bench}" eta --json 2>/dev/null)" || { [ -z "${1:-}" ] || unreadable "fleet-bench eta"; }
  [ -z "${1:-}" ] || printf '%s\n' "$raw" > "$1"
  printf '%s\n' "$raw" | jq -r --arg today "$(date +%F)" '
    select(type == "object" and .eta_epoch != null and (.finished | not))
    | .eta_epoch as $e
    | ($e | strflocaltime(if ($e | strflocaltime("%F")) == $today then "%H:%M" else "%a %H:%M" end)) as $at
    | [.session_id, ([$at, (.basis // empty | sub("^(?<k>[a-z])[a-z]*-median\\((?<n>[0-9]+)\\)( .*)?$"; "\(.k)\(.n)"))] | join(" ")), $e] | @tsv' 2>/dev/null
  return 0 # no bench, or a failed read, is no estimate: the column reads -
}

# board_cells [eta file]: collect's rows on stdin -> one line per session, in bucket order:
#   sid target sync conflicts tree pr ci plan quality stage labels idle age reason eta prs work wait task now project
# Columns 3-11 are the stages a transition is read from; idle, age and eta move without a stage
# changing, and reason rides along to explain a stage change. Newer cells come last so a
# watch.state written before them still lines up. now is what WHY shows: on a WORKING row, the
# session's last action (its reason only says busy or shell), else the reason. NIGHTLY, CHECKOUT and SHARED
# rows are rendered separately.
board_cells() {
  awk -F'\t' -v OFS='\t' -v etaf="${1:-}" -v order="$BUCKET_ORDER" '
    # minutes -> 45m, 3h12m, 2d4h; "-" when the session start is unknown
    function dur(m) {
      if (m !~ /^[0-9]+$/) return "-"
      if (m < 60) return m "m"
      if (m < 1440) return int(m / 60) "h" (m % 60) "m"
      return int(m / 1440) "d" int((m % 1440) / 60) "h"
    }
    # minutes -> 45m or 3h, rounded: a share of an age, not a clock. "-" when none or unknown.
    function hrs(m) {
      if (m !~ /^[0-9]+$/ || m == 0) return "-"
      return m < 60 ? m "m" : int(m / 60 + 0.5) "h"
    }
    # the largest wait that is not work, named; a tie goes to the first of gate, test, jobs, you, parked
    function wait_cell(g, t, j, h, p,    n, i, v, top, name) {
      n = split(g " " t " " j " " h " " p, v, " ")
      for (i = 1; i <= n; i++) if (v[i] + 0 > top + 0) { top = v[i]; name = i }
      return name ? wait_names[name] " " hrs(top) : "-"
    }
    BEGIN {
      n = split(order, o, " "); for (i = 1; i <= n; i++) rank[o[i]] = i
      split("gate test jobs you parked", wait_names, " ")
      if (etaf != "") while ((getline l < etaf) > 0) { split(l, kv, "\t"); eta[kv[1]] = kv[2] }
    }
    $1 == "NIGHTLY" || $1 == "CHECKOUT" || $1 == "SHARED" { next }
    {
      t = $2; sub(/^[^\/]*\//, "", t)
      git = ($5 != "-")
      sync = !git || $20 == "-" ? "-" : ($20 == 0 ? "current" : $20 " behind")
      conf = !git ? "-" : ($21 == "yes" ? "CONFLICT" : $21)
      tree = !git ? "-" : ($24 > 0 ? $24 " dirty" : ($25 > 0 ? $25 " ahead" : "clean"))
      pr = $6 == "-" ? "-" : "#" $6 " " tolower($22)
      ci = $23 == "-" ? "-" : tolower($23)
      plan = $16 == "-" ? "-" : $16 "/" $17
      q = ""; l = ""
      m = split($26 == "-" ? "" : $26, ls, ",")
      for (i = 1; i <= m; i++)
        if (ls[i] ~ /^quality:/) q = q (q == "" ? "" : ",") substr(ls[i], 9)
        else l = l (l == "" ? "" : ",") ls[i]
      now = $40; sub(/^Bash: /, "", now)
      print (rank[$1] ? rank[$1] : 9), $3, t, sync, conf, tree, pr, ci, plan,
            (q == "" ? "-" : q), $1, (l == "" ? "-" : l), $7 "m", dur($28), $11,
            ($3 in eta ? eta[$3] : "-"), ($33 == "" ? "-" : $33), hrs($34), wait_cell($42 + 0, $43 + 0, $35 + 0, $36 + 0, $37 + 0),
            ($39 == "" ? "-" : $39), ($1 == "WORKING" && now != "-" && now != "" ? now : $11), ($51 == "" ? "-" : $51)
    }' | sort -t$'\t' -k1,1n -k3,3 | cut -f2-
}

# transitions <previous cells file> <current cells file> -> one line per session that
# appeared, left, or changed a stage cell: "target  ci pending -> fail, stage ... (reason)". The
# new: and gone rows end in " sid=<session id>": a target like hub/dotfiles:3 is reused within a
# day, so only the id ties a close to the shepherd nudge that preceded it (ar-2013).
transitions() {
  awk -F'\t' '
    BEGIN { split("- - sync conflicts tree pr ci plan quality stage labels", name, " ") }
    NR == FNR { prev[$1] = $0; next }
    {
      seen[$1] = 1
      if (!($1 in prev)) { print $2 "  new: " $10 " (" $14 ") sid=" $1; print $2 "  project - -> " $21; next }
      split(prev[$1], p, "\t"); out = ""
      for (i = 3; i <= 11; i++)
        if (p[i] != $i) out = out (out == "" ? "" : ", ") name[i] " " p[i] " -> " $i
      # The project is the last cell, so a watch.state written before it has none: "-" is its old value.
      if (p[21] != $21) out = out (out == "" ? "" : ", ") "project " (p[21] == "" ? "-" : p[21]) " -> " $21
      if (out != "") print $2 "  " out (p[10] != $10 ? " (" $14 ")" : "")
    }
    END { for (s in prev) if (!(s in seen)) { split(prev[s], p, "\t"); print p[2] "  gone sid=" s } }' "$1" "$2"
}

# keep_blind <previous cells file> <current cells file> <blind file> -> the current cells with each
# row a failed source fed put back to its previous cells, so tick logs no blink for it and the next
# good read is compared with the last good one. <blind file> holds session ids (a row's per-row
# source failed: the PR store, the run ledger, gh api jobs, gh pr view), "+" (a remote agent-panel
# read with a gap: the previous rows it did not list are kept, not gone) or "*" (the local
# agent-panel failed: it feeds every row, so every row keeps its previous cells). A blind row with
# no previous cells waits for a good read before it is new. Any other row is logged as read: one
# blind source no longer holds the whole fleet (ar-1116, 2026-11-08 20:27 to 11-09 03:10).
keep_blind() {
  awk -F'\t' '
    FILENAME == ARGV[1] { blind[$1] = 1; next }
    FILENAME == ARGV[2] { prev[$1] = $0; order[++n] = $1; next }
    blind["*"] { next }
    !($1 in blind) { print; seen[$1] = 1; next }
    $1 in prev { print prev[$1]; seen[$1] = 1 }
    END { if (blind["*"] || blind["+"]) for (i = 1; i <= n; i++) if (!(order[i] in seen)) print prev[order[i]] }
  ' "$3" "$1" "$2"
}

# pass: one collect, its rows in PASS_ROWS, with $CACHE the scratch dir every helper of the pass
# writes. collect runs as a job in its own process group (set -m; stdin is /dev/null, so no read in
# it can stop it on SIGTTIN), so end_pass can end every process of the pass, its pipeline,
# subshells and process substitutions, before $CACHE goes. Before, an interrupt removed $CACHE under
# them: a subshell whose child handles SIGINT itself (gh, python) reads a plain non-zero exit and
# runs on into the removed dir, and a SIGINT sent to this pid alone waited out the whole pass (nc-42).
# Under fleet-state.service TMPDIR is the unit's RuntimeDirectory, which systemd removes on stop:
# its timeout kills the whole cgroup, the trap's rm with it.
pass() {
  CACHE="$(mktemp -d)"
  trap end_pass EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  set -m
  prof collect collect < /dev/null > "$CACHE/rows" &
  PASS_PID=$!
  set +m
  wait "$PASS_PID"
  PASS_PID=
  PASS_ROWS="$(< "$CACHE/rows")"
}

# end_pass: the EXIT trap. TERM, not KILL, so a git in the pass removes its lock files; pidwait
# returns once every process of the group has exited (run-bats.sh reaps the same way), bounded in
# case one ignores TERM, so nothing still writes into $CACHE when rm runs.
end_pass() {
  if [ -n "${PASS_PID:-}" ]; then
    kill -TERM -- "-$PASS_PID" 2>/dev/null
    wait "$PASS_PID" 2>/dev/null
    timeout 10 pidwait -g "$PASS_PID"
  fi
  tick_summary "was stopped after"
  rm -rf "$CACHE"
}

# tick: one pass with a fetch first (FLEET_FETCH=1), for the hub Sessions tab. git, gh and the
# transcripts have no change event to await, so fleet-state.timer runs it every minute; a pass
# costs ~12s of gh and git. It logs what moved since the last tick to watch.log (the state file
# is shared and locked, so two ticks log each change once), keeps watch.state for the next
# compare, and writes the state document with each session's eta. It then closes the agent's idle
# and surplus Playwright browsers (store browsers-reap; ar-6856). With FLEET_SESSIONS_PROFILE set
# (fleet-state.service sets it), it ends on one stderr line, the journal's, with the tick's wall and CPU
# time and each step's (prof_summary): which stage grew is read there, not guessed (ar-8456).
tick() {
  export FLEET_FETCH=1
  local rows cur new now t0 rc=0 brc=0 tick_pw0= tick_poff=0
  t0="$(date +%s)"
  if [ -n "${FLEET_SESSIONS_PROFILE:-}" ]; then
    tick_pw0=${EPOCHREALTIME//[!0-9]/}
    tick_poff="$(stat -c %s "$FLEET_SESSIONS_PROFILE" 2>/dev/null || echo 0)"
  fi
  pass; rows="$PASS_ROWS"
  prof eta eta_cells "$CACHE/eta.json" > "$CACHE/eta"
  cur="$CACHE/cells"; prof cells board_cells "$CACHE/eta" <<<"$rows" > "$cur"
  now="$(date '+%Y-%m-%d %H:%M')"
  mkdir -p "$LEDGER"
  (
    flock 9
    # Read again at the write: a pass takes up to two minutes, and a holder whose lease lapsed
    # in it must not write over the next holder's ledger (ar-3439).
    lease_held || { echo "fleet-sessions: tick skipped: the fleet lease moved during this pass" >&2; exit 3; }
    # What a source could not read did not change: those rows keep their last good cells.
    if [ -f "$LEDGER/watch.state" ]; then
      # keep_blind failing keeps the whole last state: a blink must never become the baseline.
      [ ! -s "$CACHE/blind" ] || { keep_blind "$LEDGER/watch.state" "$cur" "$CACHE/blind" > "$cur.kept" && mv "$cur.kept" "$cur"; } \
        || cp "$LEDGER/watch.state" "$cur"
      new="$(transitions "$LEDGER/watch.state" "$cur")"
      [ -n "$new" ] && sed "s/^/$now  /" <<<"$new" >> "$LEDGER/watch.log"
      prune_labels "$cur"
    fi
    cp "$cur" "$LEDGER/watch.state"
  ) 9>"$LEDGER/watch.lock" || rc=$?
  [ "$rc" != 3 ] || { tick_summary took; return 0; }
  prof release release_left "$rows"
  prof write_state write_state "$t0" "$rows" > /dev/null
  prof browsers sess_store browsers-reap --proc "$AGENT_BROWSER_PROC" --root "$AGENT_BROWSER_ROOT" \
    --idle-min "$AGENT_BROWSER_IDLE_MIN" --cap "$AGENT_BROWSER_CAP" --grace-min "$AGENT_BROWSER_CAP_GRACE_MIN" || brc=$?
  tick_summary took
  return "$brc"
}

# tick_summary <verb>: this tick's prof_summary line on stderr, once, when the tick profiles (tick_pw0, tick's local read
# by dynamic scope, is set). tick prints it as "took" when it ends; end_pass, the EXIT trap, prints it as "was stopped
# after" when the unit's timeout or a signal ends the tick first (the trap still sees tick's locals), naming the steps
# that finished: the run that times out is the one whose stages matter.
tick_summary() {
  local pc
  [ -n "${tick_pw0:-}" ] || return 0
  prof_cpu pc
  prof_summary "$FLEET_SESSIONS_PROFILE" "$tick_poff" $(( (${EPOCHREALTIME//[!0-9]/} - tick_pw0) / 1000 )) "$pc" "$1" >&2
  tick_pw0=
}

# explain <who>: one session as the last pass saw it, from the state document. It runs no pass,
# so it answers at once and can be up to one pass old, which the first line says.
explain() {
  local who="${1:-}"
  [ -n "$who" ] || { echo "usage: fleet-sessions explain <target|session|session id>" >&2; return 2; }
  [ -f "$STATE_FILE" ] || { echo "fleet-sessions: no state document at $STATE_FILE" >&2; return 1; }
  # bounded: an epoch second or a count
  jq -re --arg w "$who" --argjson now "$(date +%s)" '
    def hrs: if . == null or . == 0 then "0m" elif . < 60 then "\(.)m" else "\((. / 60 + 0.5) | floor)h" end;
    def line($k; $v): "\($k | . + ("         " | .[($k | length):]))\($v)";
    . as $d
    | [.sessions[] | select(.session_id == $w or .target == $w or (.target | sub("^[^/]*/"; "")) == $w
        or (.target | sub("^[^/]*/"; "") | sub(":[^:]*$"; "")) == $w)][0] // empty
    | ((.prs // []) | [(map(select(.state == "MERGED")) | length), length]) as [$m, $n]
    | (.time // {}) as $t
    | ["\(.target)  \(.bucket)  (state \(($now - $d.generated_epoch) / 60 | floor)m old)",
       line("task"; .topic // "-"),
       line("time"; "open \(.age_min | hrs): \($t.work_min | hrs) work, \($t.gate_min // 0 | hrs) gate, \($t.test_min // 0 | hrs) test, \($t.jobs_min | hrs) jobs, \($t.human_min | hrs) you, \($t.parked_min | hrs) parked; idle \(.idle_min | hrs) now; \(.compactions // 0) compactions"),
       line("plan"; if .phases_total then "\(.phases_done)/\(.phases_total)\(if .next_phase then ", next: \(.next_phase)" else "" end)" elif ((.reason // "") | test("plan file is missing")) then "plan file missing" else "no checklist" end),
       line("branch"; "\(.branch)\(if .pr != "-" then " (PR #\(.pr))" else "" end)"),
       line("PRs"; "\($m) merged of \($n)"),
       ((.prs // [])[] | "  \(.repo)#\(.number)  \((.state // "unknown") | ascii_downcase)\(if .merged_at then "  \(.merged_at | fromdate | strflocaltime("%a %H:%M"))" else "" end)"),
       line("doing"; .doing // "-"),
       line("said"; .said // "-"),
       line("why"; .reason),
       (.pr as $pr | .critical // empty | line("critical"; "PR #\($pr) \(.place), \(.rows | join(", ")) wait on it")),
       ((.blockers // [])[] | "  - \(.)")] | .[]' "$STATE_FILE" \
    || { echo "fleet-sessions: no session in the state document matches '$who'" >&2; return 2; }
}

# close_view [--json]: every session in the state document by its close verdict, now first, then
# after, then keep, each oldest-quiet first: where it is (bucket, phases, eta) and why. Reads the
# document `tick` wrote a minute ago, so it costs no collect; one read, so counts and rows agree.
# A document older than FLEET_STATE_STALE_SECS, or one without verdicts, is named on stderr.
close_view() {
  [ -r "$STATE_FILE" ] || { echo "fleet-sessions: no state document at $STATE_FILE" >&2; return 1; }
  local doc age
  # bounded: an epoch second or a count
  doc="$(jq -c --argjson now "$(date +%s)" '{age: ($now - (.generated_epoch // 0)),
    rows: ([.sessions[] | select((.labels // []) | index("shepherd") | not)]),
    } | .bare = (.rows | map(select(.close == null)) | length)
      | .rows |= (map(select(.close != null))
                  | sort_by((.close.verdict | {now: 0, after: 1, keep: 2}[.] // 3), -(.idle_min // 0)))' \
    "$STATE_FILE")" || return 1
  age="$(jq -r .age <<<"$doc")"
  [ "$age" -le "$(state_stale_secs)" ] \
    || echo "fleet-sessions: the state document is $((age / 60))m old: is fleet-state.timer running?" >&2
  [ "$(jq -r .bare <<<"$doc")" = 0 ] \
    || echo "fleet-sessions: $(jq -r .bare <<<"$doc") session(s) carry no verdict (a document from before close)" >&2
  if [ "${1:-}" = --json ]; then jq -c '.rows[]' <<<"$doc"; return; fi
  jq -r '.rows | [("now", "after", "keep") as $v | "\($v) \(map(select(.close.verdict == $v)) | length)"]
    | join(", ")' <<<"$doc"
  jq -r '.rows[] | [.close.verdict, (.target | sub("^[a-z]+/"; "")), .bucket,
      (if .phases_total then "\(.phases_done)/\(.phases_total) \(.pct)%" else "-" end),
      "\(.idle_min // 0)m", (.eta // "-"), .close.why] | @tsv' <<<"$doc" | column -t -s $'\t'
}

# close_self <rows>: this session's own verdict, from a fresh collect (CLOSE_SELF names it) and not
# the document, so a PR that merged a minute ago counts: `<verdict>: <why>`, then its blockers, one a
# line. Exit 0 only on now. The /wind-down auto check reads it; the holder runs it once
# close_self_ticked reads no now.
close_self() {
  local row
  row="$(awk -F'\t' -v s="$CLOSE_SELF" '$3 == s {print; exit}' <<<"$1")"
  [ -n "$row" ] || { echo "fleet-sessions: no live session $CLOSE_SELF" >&2; return 2; }
  # A row a failed source fed is not this session's state (a lock-busy agent-queue read hides its
  # running item, ar-2839), so it waits for a good read, as tick keeps its cells (keep_blind).
  if [ -n "${CACHE:-}" ] && grep -qxF -e "$CLOSE_SELF" -e '*' "$CACHE/blind" 2>/dev/null; then
    echo "after: this pass could not read $(sort -u "$CACHE/unreadable" 2>/dev/null | paste -sd, -); ask again once it reads"
    return 1
  fi
  close_report "$(json_rows <<<"$row")"
}

# close_report <row with its close verdict>: `<verdict>: <why>`, then its blockers, one a line; exit 0 only on now.
close_report() {
  jq -r '"\(.close.verdict): \(.close.why)", ((.blockers // [])[] | "blocker: \(.)")' <<<"$1"
  [ "$(jq -r .close.verdict <<<"$1")" = now ]
}

# on_worker: another machine holds the fleet lease (fleet-lease held exit 1) and this one is a fleet
# worker: the lease holder has pushed it the state document (`written_by` set), or the roster lists it. Its own pass reads no PR
# store and no run ledger, so a row it builds is blind and close --self would never approve. With no
# holder known (exit 2) it reads its own state: the roster lists every lease peer, and a lapsed lease
# must not leave the usual holder waiting on a push nobody sends.
on_worker() {
  ! fleet_lease_here || return 1
  jq -e '.written_by // empty' "$STATE_FILE" >/dev/null 2>&1 && return 0
  fleet_hosts 2>/dev/null | jq -e --arg me "$FLEET_HOST" 'select(.name == $me)' >/dev/null 2>&1
}

# close_self_held: close --self on a worker, answered from the lease holder's row for this session
# (the state document worker_state_push writes here each minute) through the one close chain, with this session as self. A
# file older than FLEET_STATE_STALE_SECS, or none, or no row for this session yet, is a wait: a stale
# row is not this session's state. The row can be that old, so what the checkout holds now (dirty
# files, files off the default branch) is read here, where it is, and added as the blockers the row
# lacks: work begun after the holder's last read must not read as nothing to land. The holder reads no
# worker's transcript, so what will wake this session (pending_wakes) is read here too, from agent-panel's
# transcript and start for it.
close_self_held() {
  local f doc age row cwd dirty=0 ahead=0 tx started wake
  f=$STATE_FILE
  doc="$(jq -c . "$f" 2>/dev/null)" && [ -n "$doc" ] \
    || { echo "after: the lease holder has sent no state to this worker yet ($f); ask again in a minute"; return 1; }
  age=$(( $(date +%s) - $(jq -r '.generated_epoch // 0' <<<"$doc") ))
  [ "$age" -le "$(state_stale_secs)" ] \
    || { echo "after: the lease holder's state is $((age / 60))m old; ask again once it is fresh"; return 1; }
  row="$(jq -c --arg s "$CLOSE_SELF" '[.sessions[]? | select(.session_id == $s)][0] // empty' <<<"$doc")"
  [ -n "$row" ] \
    || { echo "after: the lease holder has not read session $CLOSE_SELF yet; ask again in a minute"; return 1; }
  cwd="$(jq -r '.cwd // empty' <<<"$row")"
  if [ -d "$cwd" ] && git -C "$cwd" rev-parse --git-dir >/dev/null 2>&1; then
    dirty="$(dirty_paths "$cwd" "" | grep -c .)" || dirty=0
    ahead="$(unlanded_files "$cwd" "$(wp_base "$cwd")")"
  fi
  row="$(held_pr_now "$row")" || { printf '%s\n' "$row"; return 1; }
  row="$(held_item_now "$row")"
  IFS=$'\t' read -r tx started < <("${AGENT_PANEL:-agent-panel}" list --json 2>/dev/null | jq -rn --arg s "$CLOSE_SELF" '
    [inputs | select(.session_id == $s)][0] // {} | [(.transcript // "-"), (.started_at // "-" | tostring)] | @tsv')
  wake="$(pending_wakes "${tx:--}" "${started:--}" "$(date +%s)" | wake_phrase)"
  # bounded: a number or flag with a null or zero default
  row="$(jq -c --argjson d "${dirty:-0}" --argjson a "${ahead:-0}" --arg w "$wake" '
    .wake = (if $w == "" then .wake else $w end)
    | .blockers = (.blockers // [])
    | .blockers += (if $d > 0 and (.blockers | any(test("dirty file")) | not) then ["\($d) dirty file(s) here since the lease holder last read"] else [] end)
    | .blockers += (if $a > 0 and (.blockers | any(test("not on the default branch")) | not) then ["\($a) file(s) not on the default branch here since the lease holder last read"] else [] end)' <<<"$row")"
  # bounded: a numeric setting
  close_report "$(jq -c --argjson idle_close "$FLEET_IDLE_CLOSE_MIN" --argjson chat_close_h "$FLEET_CHAT_CLOSE_H" \
    --arg self "$CLOSE_SELF" --arg keep_hand_open "$FLEET_KEEP_HAND_OPEN" "$CLOSE_JQ" <<<"$row")"
}

# close_self_ticked: close --self on the lease holder, answered from this machine's own tick (state.json,
# under FLEET_STATE_STALE_SECS) through close_self_held's re-reads, but only when that says now: exit 0 with
# the report. Any other answer prints nothing and exits 1, and the caller runs the fresh collect, about 10 s
# and a whole queue listing (ar-7707). The row is up to a tick old and errs toward keeping (a phase ticked or
# a PR merged since reads open there), so only its now is taken: a now from it is the one a worker gets. A
# tick that could not read a source (`unreadable`) kept its rows' last cells, so it answers nothing.
close_self_ticked() {
  local out
  jq -e '(.unreadable // []) | length == 0' "$STATE_FILE" >/dev/null 2>&1 || return 1
  out="$(close_self_held 2>/dev/null)" || return 1
  printf '%s\n' "$out"
}

# held_pr_now <holder row> -> the row with its PR read again from this worker's own PR store. The holder's
# store is its own and polled, so a PR agent-land merged here a minute ago still reads "open, CI PENDING" in
# its row for up to a poll (ar-5947: eleven reports, ar-2786 fixed only the holder's own pass), or reads no PR
# at all: a Forgejo PR the holder's store had not listed left "N file(s) not on the default branch, no PR"
# after the landing (hc-1550: home-config#1996). prs_for asks the store to read the forge first
# (store_refresh, CLOSE_SELF is set). An OPEN PR is looked up by number in the row's checkout here; a row
# with a "no PR" blocker by the checkout's branch, newest first (never the default branch), its head in HEAD. MERGED or CLOSED replaces the
# row's open-PR and no-PR blockers with what work_blockers says for that state; files after the merge stay
# held by the "not on the default branch" blocker close_self_held adds. A store that cannot be read is a wait
# (exit 1, said on stdout), never the holder's stale OPEN; a PR the store here does not list (no origin, an
# unlisted repo), still reads open, or (for a no-PR row) cannot be read keeps the holder's row, which keeps the session. The lookup is in the
# cwd's repo only: a worker row's PR is always its checkout's (worker_git_facts).
held_pr_now() {
  local row="$1" pr state cwd branch base line line_pr s ci head why what
  IFS=$'\t' read -r pr state cwd < <(jq -r '[.pr // "-", .pr_state // "-", .cwd // "-"] | @tsv' <<<"$row")
  if ! { [ -d "$cwd" ] && git -C "$cwd" rev-parse --git-dir >/dev/null 2>&1; }; then printf '%s\n' "$row"; return 0; fi
  if [[ "$pr" =~ ^[0-9]+$ ]]; then
    [ "$state" = OPEN ] || { printf '%s\n' "$row"; return 0; }
  else
    # Only a row that says it has no PR, on a branch that is not the default one (an unresolved base reads nothing).
    pr="" base="$(wp_base "$cwd")" branch="$(git -C "$cwd" branch --show-current 2>/dev/null)"
    if [ -z "$base" ] || [ -z "$branch" ] || [ "$branch" = "${base#*/}" ] \
       || ! jq -e '(.blockers // []) | any(test(", no PR$"))' <<<"$row" >/dev/null 2>&1; then
      printf '%s\n' "$row"; return 0
    fi
  fi
  # Its own pass cache (prs_for and store_refresh write under CACHE), local so a caller's pass cache is untouched.
  local CACHE
  CACHE="$(mktemp -d)"
  # The scratch goes however held_pr_now_read ends. Not a RETURN trap: a traced test run (tests/run-bats.sh
  # FN_TRACE) owns that trap, and under its functrace one fires on every nested return (tests/lint.sh rule 8).
  # The `||` turns set -e off inside it; fleet-sessions runs without it (set -uo pipefail), so nothing changes.
  local rc=0
  held_pr_now_read || rc=$?
  rm -rf "$CACHE"
  return "$rc"
}

# held_pr_now_read -- held_pr_now's work past its scratch, in held_pr_now's locals.
held_pr_now_read() {
  if [ -n "$pr" ]; then what="PR #$pr" line="$(prs_for "$cwd" | awk -F'\t' -v n="$pr" '$2 == n {print; exit}')"
  else what="branch $branch" line="$(prs_for "$cwd" | awk -F'\t' -v b="$branch" '$1 == b {print; exit}')"; fi
  # Only a failed refresh or PR list read is a wait: a trains or labels parse does not touch the PR's state.
  if grep -q -e '^PR store refresh (' -e '^PR store (' "$CACHE/unreadable" 2>/dev/null; then
    # A no-PR row the store cannot answer for keeps the holder's row, which keeps the session; only a stale OPEN is a wait.
    [ -n "$pr" ] || { printf '%s\n' "$row"; return 0; }
    echo "after: this worker could not read $(sort -u "$CACHE/unreadable" | paste -sd, -) for $what; ask again once it reads"
    return 1
  fi
  IFS=$'\t' read -r _ line_pr s ci head _ <<<"$line"
  case "${s:-}" in MERGED|CLOSED) ;; *) printf '%s\n' "$row"; return 0 ;; esac
  # A branch name can be reused: the PR found by it is this work's only when its head is in HEAD.
  [ -n "$pr" ] || git -C "$cwd" merge-base --is-ancestor "${head:--}" HEAD 2>/dev/null || { printf '%s\n' "$row"; return 0; }
  local nopr=false; [ -n "$pr" ] || nopr=true
  pr="$line_pr"
  why="$(work_blockers '' idle 0 0 0 30 1 0 0 "$pr" "$s" "${ci:--}" 1 - 1/1 -)"
  # A merge settles the plan-less "nothing merged" reason too (work_blockers' merged); a close without one does not.
  # bounded: a number, flag or timestamp
  jq -c --arg n "$pr" --arg s "$s" --arg ci "${ci:--}" --arg why "$why" --argjson nopr "$nopr" '
    .pr = $n | .pr_state = $s | .ci = (if $ci == "-" then null else $ci end)
    | .blockers = ([(.blockers // [])[] | select(test("^PR #" + $n + " (open|failed validation)") or ($nopr and test(", no PR$"))
                     or ($s == "MERGED" and test("^(no plan file|plan has no ## Phases checklist) and nothing merged$")) | not)]
                   + ($why | split("; ") | map(select(. != ""))))' <<<"$row"
}

# held_item_now <holder row> -> the row without an item blocker ("its item <slug> is running here", "is still
# open with every phase done or queued", "waits until watch <w> reads OK, ...", "failed: its PR <refs> closed
# without merging") whose item this worker's queue no longer reads running here. agent-land moves the item done
# here, `agent-queue move <slug> queued` requeues it and `move <slug> waiting` parks it, while the holder reads the queue store only
# once it has synced, so its row still held the session on the item it had just closed (hc-1550: hc-1547 after
# home-config#1996), requeued (ar-8986: ar-8865) or parked waiting on an ask (ar-8936: verify-tr-605-3-t2 moved its
# item to waiting and close --self still read it running here). Every one of those blockers comes from an item
# running in this session (item_of's own:), so only an item this worker's queue reads running keeps it, and only
# while it is this run's: host: unset or FLEET_HOST, or this session the newest in its sessions: (a host: that
# names a peer while this session still claims it last is a name that differs, never a hand-off). Waiting,
# review, done, queued, or running on a peer host under a newer session drops it. The slug alone decides: slugs
# are unique queue ids. A read that fails keeps the blocker.
held_item_now() {
  local row="$1" slug st host last
  local -a moved_slugs=()
  while IFS= read -r slug; do
    [ -n "$slug" ] || continue
    IFS=$'\t' read -r st host last < <("${AGENT_QUEUE:-agent-queue}" show "$slug" --json 2>/dev/null \
      | jq -r '[.state, .host, (.sessions // "" | split(" ") | map(select(. != "")) | last)]
               | map(. // "" | if . == "" then "-" else . end) | @tsv' 2>/dev/null) || continue
    # Empty fields read "-": a tab IFS folds an empty field and shifts the later ones left.
    [ "$st" != - ] || continue
    [ "$st" = running ] && { [ "$host" = - ] || [ "$host" = "${FLEET_HOST:-}" ] || [ "$last" = "${CLOSE_SELF:-}" ]; } \
      || moved_slugs+=("$slug")
  done < <(jq -r '(.blockers // [])[] | capture("^its item (?<s>[^ ]+) (is running here|is still open with every phase done or queued|waits until watch [^ ]+ reads OK, every phase done or queued|failed: its PR [^ ]+ closed without merging)$").s' <<<"$row" 2>/dev/null)
  [ ${#moved_slugs[@]} -gt 0 ] || { printf '%s\n' "$row"; return 0; }
  jq -c --args '($ARGS.positional) as $d
    | .blockers = [(.blockers // [])[] | select((capture("^its item (?<s>[^ ]+) (is running here|is still open with every phase done or queued|waits until watch [^ ]+ reads OK, every phase done or queued|failed: its PR [^ ]+ closed without merging)$").s // "") as $s
                     | $s | IN($d[]) | not)]' "${moved_slugs[@]}" <<<"$row" 2>/dev/null || printf '%s\n' "$row"
}

# worker_state_push <state document>: on the lease holder, every fleet worker this pass reached (the roster less
# `silent`) gets the whole document as its own state.json, over the one ssh path (fleet_put): its rows lose their "<host>@"
# prefix and host, the holder's rows gain them, `host` names the worker and `written_by` the holder. A worker's
# own pass is blind (on_worker), so this is how its views (tmx pick, the hub Sessions tab, list_view) and
# close --self (close_self_held) read the fleet. A worker that does not answer keeps its last file, which ages out.
worker_state_push() {
  lease_held || return 0
  local h pids=()
  while IFS= read -r h; do
    [ -n "$h" ] && [ "$h" != "$FLEET_HOST" ] || continue
    worker_view "$h" "$1" | fleet_put "$h" fleet/state.json fleet/holder-state.json >/dev/null 2>&1 &
    pids+=("$!")
  done < <(fleet_hosts 2>/dev/null | jq -r --slurpfile d "$1" '.name | select(IN($d[0].silent[]?.host) | not)')
  # A worker that refused or missed the push keeps its last file; the pass goes on either way.
  [ ${#pids[@]} -eq 0 ] || wait "${pids[@]}" || :
  return 0
}

# worker_view <worker> <state document> -> the document as that worker reads it (worker_state_push).
worker_view() {
  jq -c --arg h "$1" --arg me "${FLEET_HOST:-}" '
    .written_by = (.host // $me) | .host = $h
    | .sessions |= map(
        if .target == null then .
        elif .host == $h then .host = null | .target |= ltrimstr($h + "@")
        elif .host == null then .host = $me | .target = ($me + "@" + .target)
        else . end)' "$2"
}

# takeover_pages -> {"<sid>\t<fact>": true} for each page line in $TAKEOVERS (json_rows' takeover_paged), with or
# without its epoch; the shepherd drops a line once its session works again (takeover_unpage). No ledger
# is no page; one that cannot be read is named unreadable and read as none, so the pass says what it could not see.
# The ledger only grows, so json_rows takes this by file (--slurpfile), never as one argument (128 KB cap).
takeover_pages() {
  local pages
  [ -e "$TAKEOVERS" ] || { echo '{}'; return 0; }
  pages="$(awk -F'\t' '$1 == "page" && NF >= 3 { print $2 "\t" $3 }' "$TAKEOVERS" 2>/dev/null)" \
    || { unreadable "takeover ledger $TAKEOVERS"; echo '{}'; return 0; }
  jq -Rn '[inputs | select(length > 0) | {(.): true}] | add // {}' <<<"$pages"
}

# blind_rows -> {sid: true} for each row a source failed this pass ($CACHE/blind, keep_blind's set), "*" for
# every row. {} outside a pass or with no failure; a set it cannot read leaves every row blind.
blind_rows() {
  [ -n "${CACHE:-}" ] && [ -e "$CACHE/blind" ] || { echo '{}'; return 0; }
  jq -Rn '[inputs | select(length > 0) | {(.): true}] | add // {}' "$CACHE/blind" || echo '{"*": true}'
}

# json_rows: collect's rows on stdin -> one JSON object per row (the --json contract), each with
# its close verdict (CLOSE_JQ). `by` is who started the session, the one field every live reader
# takes: its item's `by` (agent-queue ORIGIN_BY), hand for a session with no item or an item that
# names no origin (a --running record), null for the shepherd's own. `takeover_paged`: the shepherd paged the
# human about this session's current fact after a failed takeover (a `page` line in $TAKEOVERS, keyed on sid and
# fact as takeover_sample writes it), so it waits on the human (WAITS_JQ) until its fact moves on (ar-8000).
# `blind`: a source this row reads failed this pass (blind_rows), so its bucket rests on missing facts:
# fleet-bench never counts it as a stall (ar-5878).
json_rows() {
  local closed
  closed="$(find "$CLOSED" -mindepth 1 -maxdepth 1 -type f -printf '%f\n' 2>/dev/null | jq -Rn '[inputs | {(.): true}] | add // {}')"
  # bounded: a numeric setting
  jq -cR --argjson idle_close "$FLEET_IDLE_CLOSE_MIN" --argjson chat_close_h "$FLEET_CHAT_CLOSE_H" --slurpfile closed <(printf '%s\n' "$closed") \
    --slurpfile blind <(blind_rows) --slurpfile paged <(takeover_pages) --arg keep_hand_open "$FLEET_KEEP_HAND_OPEN" ${CLOSE_SELF:+--arg self "$CLOSE_SELF"} 'split("\t") | {bucket: .[0], target: .[1], session_id: .[2],
      close_sent: ($closed[0][.[2]] // false), blind: ($blind[0]["*"] or $blind[0][.[2]]), takeover_paged: ($paged[0][.[2] + "\t" + ((.[29] // "") | if . == "" then "-" else . end)] // false),
      cwd: .[3], branch: .[4], pr: .[5], idle_min: (.[6] | tonumber), context_tokens: (.[7] | tonumber),
      plan_file: .[8], nudged: (.[9] == "1"), reason: .[10], pane: .[11], escalated: (.[12] == "1"),
      owners: (if .[13] == "-" then [] else .[13] | split(",") end),
      dispatch: (if .[14] == "-" then null else .[14] end),
      phases_done: (if .[15] == "-" then null else .[15] | tonumber end),
      phases_total: (if .[16] == "-" then null else .[16] | tonumber end),
      next_phase: (if .[17] == "-" then null else .[17] end), finished: (.[18] == "1"),
      behind: (if .[19] == "-" then null else .[19] | tonumber end),
      conflicts: (if .[20] == "-" then null else .[20] == "yes" end),
      pr_state: (if .[21] == "-" then null else .[21] end), ci: (if .[22] == "-" then null else .[22] end),
      dirty: (if .[23] == "-" then null else .[23] | tonumber end),
      ahead: (if .[24] == "-" then null else .[24] | tonumber end),
      labels: (if .[25] == "-" then [] else .[25] | split(",") end),
      activity: (if .[26] == "-" then null else .[26] end),
      age_min: (if (.[27] // "-") == "-" then null else .[27] | tonumber end),
      asks: ((.[28] // "0") | tonumber), parked_asks: ((.[71] // "0") | tonumber? // 0),
      fact: .[29],
      blockers: (if (.[30] // "-") == "-" then [] else .[30] | split("; ") end),
      prs: ((.[31] // "[]") | fromjson),
      time: {work_min: ((.[33] // "0") | tonumber), gate_min: ((.[41] // "0") | tonumber),
             test_min: ((.[42] // "0") | tonumber), jobs_min: ((.[34] // "0") | tonumber),
             human_min: ((.[35] // "0") | tonumber), parked_min: ((.[36] // "0") | tonumber)},
      # The one count of the work time of a session (overdue_of, the fleet-bench samples): the closed
      # minutes of its transcript but those waiting on the human or parked, plus the open gap while a job runs.
      active_min: (. as $c | ([$c[33], $c[41], $c[42], $c[34]] | map((. // "0") | tonumber) | add)
        + (if ($c[56] // "-") | IN("gate", "test", "build", "checkout", "agent", "jobs") then $c[6] | tonumber else 0 end)),
      compactions: ((.[37] // "0") | tonumber),
      topic: (if (.[38] // "-") == "-" then null else .[38] end),
      doing: (if (.[39] // "-") == "-" then null else .[39] end),
      said: (if (.[40] // "-") == "-" then null else .[40] end),
      main_red: (if (.[43] // "-") == "RED" then true elif (.[43] // "-") == "OK" then false else null end),
      phases: ((.[44] // "[]") | fromjson),
      account: (if (.[45] // "-") == "-" then null else .[45] end),
      item: (if (.[46] // "-") == "-" then null else
        (.[46] | split(",")) as $s
        | {slug: $s[0], is: .[47], row: (if .[48] == "-" then null else .[48] end)}
        + (if ($s | length) > 1 then {also: $s[1:]} else {} end) + (if (.[72] // "-") == "-" then {} else {canary: .[72]} end) end),
      by: (if (.[25] // "-") | split(",") | index("shepherd") then null
           elif .[49] != "-" then .[49] else "hand" end),
      project: (if (.[50] // "") == "" then null else .[50] end),
      host: (if (.[51] // "-") == "-" then null else .[51] end),
      activity_line: (if (.[52] // "-") == "-" then null else .[52] end),
      own_asks: ((.[53] // "0") | tonumber), in_plan_mode: ((.[54] // "0") == "1"),
      context_window: ((.[55] // "0") | tonumber | if . > 0 then . else null end),
      open_job: (if (.[56] // "-") == "-" then null else .[56] end),
      wait_min: (if (.[57] // "-") == "-" then null else .[57] | tonumber end),
      landing_queue: (if (.[58] // "-") == "-" then null else .[58] | tonumber end),
      # The PRs holding the landing slot of that same repo (landing_of), with landing_queue the depth of the repo the gate lands in.
      landing_slot: (if (.[76] // "-") == "-" then null else .[76] | split(",") end),
      phase_runner: (if (.[59] // "-") == "-" then null else .[59] end),
      phase_queued: ((.[60] // "-") == "1"),
      wake: (if (.[61] // "-") == "-" then null else .[61] end),
      critical: (if (.[62] // "-") == "-" then null else {rows: (.[62] | split(",")), place: .[63]} + (if (.[73] // "-") == "-" then {} else {item: .[73]} end) + (if (.[75] // "-") == "-" then {} else {item_priority: .[75]} end) end),
      # The human is looking at it (attached in agent-panel: the active window of an attached tmux
      # session). Not a close step (no presence keeps, fleet-states.md): close_sample never closes a
      # window on screen, so session-close-overdue skips a row with it.
      attached: ((.[64] // "0") == "1"),
      # The manual (default) permission mode is investigate-only and set by the human: the close verdict keeps it (step:manual).
      in_manual_mode: ((.[65] // "0") == "1"),
      # fleet-dispatch restore reopened it: the quiet it had when its server was last seen (CLOSE_JQ).
      quiet_before_min: (if (.[66] // "-") == "-" then null else .[66] | tonumber end),
      # The repo and PR the queue gate of the session lands, where its lander runs in another worktree (queue_gate_of).
      wait_repo: (if (.[67] // "-") == "-" then null else .[67] end),
      wait_pr: (if (.[68] // "-") == "-" then null else .[68] end), wait_project: (if (.[74] // "-") == "-" then null else .[74] end),
      # The model id running (agent-panel, from the last turn of the transcript), null before the first turn, never guessed.
      # A run whose log names no model has none: hub-core takes the model of its queue item, and shortens either (costs::alias).
      model: (if (.[69] // "-") == "-" then null else .[69] end),
      # The harness agent-panel found running (claude, codex, opencode, agy); hub-core prefers the one of the queue item.
      harness: (if (.[70] // "-") == "-" then null else .[70] end),
      # A NIGHTLY row the shepherd leaves until then (epoch), in its column 43: the run ledger row of a rate limit, or the settle of a one-run red (main_rows, ar-7198).
      wait_until: (if .[0] != "NIGHTLY" or (.[43] // "-") == "-" then null else .[43] | tonumber end)} | '"$CLOSE_JQ"
}

# overdue_of <now epoch> <rows file> <eta file> -> {session_id: verdict}: the one overdue rule, which
# write_state puts on each session as `overdue` and every reader takes (the shepherd's nudge, Home,
# the phone, agent-web). A plan's open phase is overdue once it has worked twice its fleet-bench estimate
# (`fleet-bench eta --json` lines: phase_min, phase_since_epoch) and at least FLEET_OVERDUE_MIN (default 60 min, the least a phase runs before it can be overdue, whatever its eta). Its age
# is work time, the running session's active_min, never wall clock: on the plan's own row, active_min
# now less phase_active_base (fleet-bench: active_min when the phase opened), and on a runner, whose
# session is the phase's, its whole active_min; capped at the wall-clock age. A phase paused overnight
# on the human or parked does not age (2026-11-06 dotfiles:6 read 437m for 7h of human wait, ar-528);
# with no base sampled yet there is no verdict. Not
# overdue: a finished plan; a phase whose queue item has not started (phase_queued: queued, held by an
# after: or at: gate, or a gated board row; ar-528), since nothing works it yet; a session in a landing
# wait (wait_min, or landing_queue: set while the session's gate is queued or its open PR is in the landing
# queue, rides a train or was refused by the slot holder, whether or not a gate is live to give it minutes, and
# 0 is still set; on 2026-11-15 unity-core-playground-agent-3 sat 3.5h in the landing queue with #2726
# green and was nudged overdue, ar-2525; ar-8854). The verdict goes on the session running the phase
# (phase_runner), not on every session on the plan file (ar-1497); a runner with no row of its own
# leaves it on the plan row. One verdict a session, the longest open: {phase ("phase k/n"), name,
# age_min, expected_min, limit_min, escalate_min (how long a nudge waits before it goes to the human:
# a phase-length, at least the floor), basis, plan_target (the row whose plan it is)}.
overdue_of() {
  # bounded: a number, flag or timestamp; a number or flag with a null or zero default
  jq -cn --argjson now "$1" --argjson floor "${FLEET_OVERDUE_MIN:-60}" --slurpfile r "$2" --slurpfile e "$3" '
    ($r | map({key: .session_id, value: .}) | from_entries) as $rows
    | ($r | map(.target | split(":")[0])) as $live
    | [$e[] | objects
       | select((.finished | not) and .phase_min != null and .phase_since_epoch != null
                and $rows[.session_id] != null and .phases_done < .phases_total)
       | $rows[.session_id] as $o
       | select(($o.wait_min == null and $o.landing_queue == null) and ($o.phase_queued | not))
       | ([2 * .phase_min, $floor] | max) as $limit | (($now - .phase_since_epoch) / 60 | floor) as $wall
       | select($wall >= $limit)
       | ($o.phase_runner // null) as $run
       | (if $run == null or $run == ($o.target | split(":")[0]) or ($live | index($run) | not) then $o
          else ($r | map(select((.target | split(":")[0]) == $run))[0]) end) as $at
       | select($at != null and ($at.wait_min == null and $at.landing_queue == null) and $at.active_min != null)
       | (if $at == $o then .phase_active_base else 0 end) as $base
       | select($base != null)
       | ([[$at.active_min - $base, 0] | max, $wall] | min) as $age
       | select($age >= $limit)
       | {key: $at.session_id,
          value: {phase: "phase \(.phases_done + 1)/\(.phases_total)",
                  name: (if $at == $o then ($o.next_phase // "-")
                         else (([$o.phases[]? | select(.state == "open")][0].name) // $o.next_phase // "-") end),
                  age_min: $age, expected_min: .phase_min, limit_min: $limit,
                  escalate_min: ([.phase_min, $floor] | max), basis: (.basis // null), plan_target: $o.target}}]
    | group_by(.key) | map(max_by(.value.age_min)) | from_entries'
}

# write_state <started epoch> <rows>: print the rows as --json does, and replace the state
# document with them, each session carrying its eta cell (eta_cells, reused from tick's pass). The document is built beside the target and renamed into place, so a
# reader never sees half of one, and a pass that started before the one already written
# (a slow 10-minute pass finishing after an ask-event pass) leaves the newer document alone.
write_state() {
  local t="$1" rows="$2" json dir tmp asks prev stopped
  [ -f "$CACHE/eta" ] || eta_cells "$CACHE/eta.json" > "$CACHE/eta"
  json="$( [ -n "$rows" ] && json_rows <<<"$rows")"
  [ -n "$json" ] && printf '%s\n' "$json"
  dir="$(dirname "$STATE_FILE")"
  mkdir -p "$dir" || return 1
  asks="$(agent-ask list --all --pending 2>/dev/null)" || unreadable agent-ask
  # A hold that has stopped every dispatch pass (hub Home's Stopped row); rc 1 is "stopped", not a failure.
  stopped="$(fleet-dispatch stopped --json 2>/dev/null)"
  tmp="$(mktemp "$dir/.state.XXXXXX")" || return 1
  # The rows and asks go in by file: 77 sessions came to 136 KB, past the kernel's 128 KB cap on one argument.
  printf '%s' "$json" > "$CACHE/rows" && printf '%s' "$asks" > "$CACHE/asks" || return 1
  overdue_of "$t" "$CACHE/rows" "$CACHE/eta.json" > "$CACHE/overdue" || { unreadable "overdue verdicts"; echo '{}' > "$CACHE/overdue"; }
  # bounded: a number, flag or timestamp
  if ! jq -n --argjson t "$t" --arg me "${FLEET_HOST:-}" --arg unread "$(sort -u "$CACHE/unreadable" 2>/dev/null)" --arg silent "$(sort -u "$CACHE/silent" 2>/dev/null)" \
       --arg order "$BUCKET_ORDER" --arg finished "$BUCKET_FINISHED" --arg progress "$BUCKET_IN_PROGRESS" --arg idle_line "$FLEET_IDLE_MIN" \
       --rawfile asks "$CACHE/asks" --rawfile rows "$CACHE/rows" --arg stopped "$stopped" --rawfile eta "$CACHE/eta" --slurpfile od "$CACHE/overdue" '
      ($rows | split("\n") | map(select(length > 0) | fromjson)) as $r
      | ($eta | split("\n") | map(select(length > 0) | split("\t") | {key: .[0], value: {eta: .[1], at: (.[2] // "" | tonumber? // null)}})
         | from_entries) as $e
      | {schema: 2, generated_epoch: $t, generated_at: ($t | todate),
         # The machine that wrote this (fleet-hosts.sh FLEET_HOST): a row with no host runs here.
         host: (if $me == "" then null else $me end),
         # idle_min: the idle line (FLEET_IDLE_MIN) past which a session reads idle; the waits rule of fleet-dispatch reads it (ar-4662).
         vocab: {buckets: ($order | split(" ")), finished: ($finished | split(" ")), in_progress: ($progress | split(" ")), idle_min: ($idle_line | tonumber? // null)},
         unreadable: ($unread | split("\n") | map(select(length > 0))),
         silent: ($silent | split("\n") | map(select(length > 0) | fromjson)),
         sessions: ($r | map(select(.bucket | IN("NIGHTLY", "CHECKOUT", "SHARED") | not)
                     | if $e[.session_id] then .eta = $e[.session_id].eta | .eta_epoch = $e[.session_id].at else . end
                     | .overdue = ($od[0][.session_id] // null))),
         main: ($r | map(select(.bucket | IN("NIGHTLY", "CHECKOUT"))
                     | {repo: .target, id: .session_id, reason, fact, nudged, escalated, owners, wait_until})),
         shared: ($r | map(select(.bucket == "SHARED")
                     | {test: .target, id: .session_id, reason, fact, nudged, escalated, owners})),
         asks: [$asks | split("\n")[] | select(length > 0) | split("\t") | . as $c
                | {id: .[0], project: .[1], kind: .[4], question: (.[5] // "" | .[0:160]),
                   task: (if (.[7] // "") == "" then null else .[7] end), created: .[11],
                   session: (if (.[12] // "") == "" then null else .[12] end),
                   claude_session: (if (.[15] // "") == "" then null else .[15] end),
                   recommend: (if (.[10] // "") == "" then null else .[10] end),
                   judge: (if (.[16] // "") == "" then null else .[16] end)}
                  # audit_of is set only on an audit: hub-core Needs you leaves those out
                  | if ($c[32] // "") != "" then . + {audit_of: $c[32]} else . end
                  # judge_level is the answer judge level (self, repo, fleet, critical): the briefing batches an ask below critical
                  | if ($c[33] // "") != "" then . + {judge_level: $c[33]} else . end],
         stopped: [$stopped | split("\n")[] | fromjson? | objects]}
      # Every bucket with its count, zeros included: a reader that keys on the buckets present
      # would keep the last non-zero count of a bucket after it empties (agent-mqtt-publish did).
      # The shepherd pass (label shepherd) is listed but not counted: it is not an agent session.
      | .counts = ((.sessions | map(select((.labels // []) | index("shepherd") | not) | .bucket)) as $b
          | (($order | split(" ")) + $b | unique)
          | map(. as $k | {key: $k, value: ($b | map(select(. == $k)) | length)}) | from_entries)' > "$tmp"; then
    rm -f "$tmp"; echo "fleet-sessions: could not build $STATE_FILE" >&2; return 1
  fi
  exec 8>"$dir/.lock"
  flock -w 30 8 || { rm -f "$tmp"; echo "fleet-sessions: $dir/.lock busy" >&2; return 1; }
  prev="$(jq -r '.generated_epoch // 0' "$STATE_FILE" 2>/dev/null)"
  if [ "${prev:-0}" -gt "$t" ] 2>/dev/null; then rm -f "$tmp"; return 0; fi
  # The document counts a session as live until a write drops it, so the wake an item's close writes (agent-queue)
  # can reach a kick that still sees it live and starts nothing. The write that lowers the count is the event: wake
  # a kick once the new document is in place, so it reads the lower count (ar-5046). Here, not in tick, so a hand
  # or shepherd --write that lowers the count wakes it too. A stale old document can add one harmless extra kick.
  local was now_live
  was="$(fleet_live_count "$STATE_FILE")"
  mv -f "$tmp" "$STATE_FILE" || return 1
  now_live="$(fleet_live_count "$STATE_FILE")"
  if [[ "$now_live" =~ ^[0-9]+$ ]]; then
    if [[ "$was" =~ ^[0-9]+$ ]] && [ "$now_live" -lt "$was" ]; then
      dispatch_wake "fleet-sessions: live sessions $was -> $now_live"
    fi
  else
    echo "fleet-sessions: could not read the live count from $STATE_FILE, so no kick is woken for a drop" >&2
  fi
  # Only the fleet-lease holder publishes: a hand --write on another host, or a pass that outlived
  # its lease, would write the copy fleet-lease renew just removed there (ar-4375).
  if lease_held; then
    prom_textfile fleet_sessions.prom sessions_prom "$STATE_FILE" ||
      echo "fleet-sessions: could not write fleet_sessions.prom" >&2
  else
    echo "fleet-sessions: fleet_sessions.prom not published: this machine does not hold the fleet lease" >&2
  fi
  tmux_project "$STATE_FILE"
  worker_state_push "$STATE_FILE"
}

# sessions_prom <state document> -> the fleet_sessions.prom lines: one series per session per
# fact it has, labelled {target, project, bucket}, an info series joining each target to its
# session_id (the label claude_code_* metrics carry), bucket counts, and the open asks unless
# agent-ask could not be read. project is the row's own, from resolve_project_name.
sessions_prom() {
  jq -r "$PROM_JQ"'
    def per($name; $help; f): gauge($name; $help;
      .sessions | sort_by(.target)[] | select((.labels // []) | index("shepherd") | not)
      | [{target, project: (.project // ""), bucket}, f]);
    per("agent_session_context_tokens"; "Context tokens the session holds."; .context_tokens),
    per("agent_session_idle_minutes"; "Minutes since the session went idle, by agent-panel."; .idle_min),
    per("agent_session_age_minutes"; "Minutes since the session started."; .age_min),
    per("agent_session_phases_done"; "Phases ticked in the plan checklist of the session."; .phases_done),
    per("agent_session_phases_total"; "Phases in the plan checklist of the session."; .phases_total),
    per("agent_session_behind"; "Commits the branch of the session is behind its base."; .behind),
    per("agent_session_dirty"; "Uncommitted files in the worktree of the session."; .dirty),
    gauge("agent_session_info"; "Joins a session target to its Claude Code session_id; always 1.";
      .sessions | sort_by(.target)[] | select((.session_id // "") != "")
      | [{target, project: (.project // ""), session_id}, 1]),
    gauge("agent_sessions"; "Live sessions per fleet-sessions bucket.";
      .counts | to_entries[] | [{bucket: .key}, .value]),
    gauge("agent_session_bucket"; "Place of a bucket in the order that needs the human first (0 is first), with its finished and in-progress flags.";
      .vocab as $v | $v.buckets | to_entries[] | .value as $b
      | [{bucket: $b, finished: (if ($v.finished | index($b)) then "1" else "0" end),
          in_progress: (if ($v.in_progress | index($b)) then "1" else "0" end)}, .key]),
    gauge("agent_sessions_unlinked"; "Live sessions with no agent-queue item, by the item_of join.";
      [{}, ([.sessions[] | select((.labels // []) | index("shepherd") | not)
             | select(.bucket != "NIGHTLY" and .bucket != "SHARED" and .item == null)] | length)]),
    gauge("agent_asks_open"; "Pending asks waiting on the human.";
      if (.unreadable | index("agent-ask")) then empty else [{}, (.asks | length)] end)' "$1"
}

# list_view: the bare table (a row per session, grouped by bucket) from the state document, the one
# every view reads, so it costs no pass. On a worker the document is the lease holder's push
# (worker_state_push). Its age is the first line; one older than FLEET_STATE_STALE_SECS, or none, exits 1
# naming --fresh (a full pass) and the timer, and never runs a pass of its own.
list_view() {
  local f=$STATE_FILE where="" epoch age
  local fix="run \`fleet-sessions --fresh\` or check fleet-state.timer"
  if on_worker; then
    # A worker runs no timer, and its own pass is blind (on_worker): only the lease holder's push helps.
    where=" (pushed by the lease holder)"
    fix="the lease holder pushes this document each minute: ask again shortly, or check fleet-state.timer on the lease holder"
  fi
  [ -r "$f" ] || { echo "fleet-sessions: no state document at $f: $fix" >&2; return 1; }
  epoch="$(jq -r '.generated_epoch // empty' "$f" 2>/dev/null)"
  [[ "$epoch" =~ ^[0-9]+$ ]] || { echo "fleet-sessions: $f is not a state document: $fix" >&2; return 1; }
  age=$(( $(date +%s) - epoch ))
  if [ "$age" -gt "$(state_stale_secs)" ]; then
    echo "fleet-sessions: the state document $f is $((age / 60))m old: $fix" >&2
    return 1
  fi
  echo "state document $((age / 60))m old$where; \`fleet-sessions --fresh\` runs a full pass"
  # Fields join on the unit separator, not @tsv, which would double a backslash in a reason. A row's
  # target sorts as the full pass sorts it (server prefix first) and prints without that prefix.
  jq -r --arg order "$BUCKET_ORDER" '(.vocab.buckets // ($order | split(" "))) as $order
    | def s: if . == null then "" else tostring | gsub("[\t\n\u001f]"; " ") end;
    [(.main // [] | .[] | [((.fact // "NIGHTLY") | split(" ")[0]), .repo, "-", "-", 0, .reason, .nudged, "-", "-"]),
       (.shared // [] | .[] | ["SHARED", .test, "-", "-", 0, .reason, .nudged, "-", "-"]),
       (.sessions[] | [.bucket, .target, .branch, .pr, (.idle_min // 0), .reason, .nudged,
                       (.dispatch // "-"), ((.labels // []) | if length == 0 then "-" else join(",") end)])]
    | . as $rows
    | (["NIGHTLY", "CHECKOUT", "SHARED"] + $order)[] as $b
    | ($rows | map(select(.[0] == $b)) | sort_by(.[1])) as $g
    | select($g | length > 0)
    | "H\u001f\($b)", ($g[] | "R\u001f" + (.[1:] | .[0] |= sub("^[^/]*/"; "") | map(s) | join("\u001f")))' "$f" \
    | awk -F'\037' '$1 == "H" { print $2; next }
        { printf "  %-44s %-28s %-6s %4sm  %s%s%s%s\n", $2, $3, $4, $5, $6, ($7 == "true" ? "  (nudged)" : ""),
            ($8 != "-" ? "  [dispatch: " $8 "]" : ""), ($9 != "-" ? "  [labels: " $9 "]" : "") }'
}
