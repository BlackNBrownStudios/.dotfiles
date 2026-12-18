# shellcheck shell=bash
# fleet-shepherd lib/check.sh: What is due and the check pass: the check, due, route, skip, infra, ghost-runs and sweep-cancel subcommands, receipts, skips and the routing table.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# cmd_due: the due lines of the state document. A main row whose wait_until is ahead (fleet-sessions'
# run ledger row under a GitHub rate limit, until its reset plus a sync) is not due: the limit clears
# itself, and one that outlasts it is due then as an ownerless nightly red (ar-230). A repo's row waits the
# same way while the next run after a one-run red is still open (fleet-sessions' settle, ar-7198).
# A STALLED headless run (GATEWAY_RUN_JQ) gets no nudge line: no channel reaches it, and takeover_sample takes it over.
cmd_due() {
  [ -r "$STATE_FILE" ] || die "no state document at $STATE_FILE"
  local out
  # bounded: one entry per shared item, a handful; the held sessions, a handful; a numeric setting
  out="$(jq -r --argjson items "$(shared_items)" --argjson off "$(nudge_held_off)" --argjson needs_min "$FLEET_SHEPHERD_NEEDS_NUDGE_MIN" \
    "$FIN_JQ$KEPT_JQ$GATEWAY_RUN_JQ$CLOSE_NUDGE_JQ$PANE_TAG_JQ$SAY_JQ$ASK_WAIT_JQ$HELD_JQ$NEEDS_NUDGE_JQ"'
    ( (.main // [])[] | select((.escalated | not) and (.owners // []) == [] and (.wait_until // 0) <= now)
      | "nightly red: \(.repo) (\(.reason // "-"))" )
  , ( (.shared // [])[] | select(.escalated | not) | . as $r
      | ($items[$r.fact] // null) as $item
      | if $item == null then
          "shared red: \(.reason); then: fleet-sessions escalate \(.id) \"\(.fact)\""
        elif (.nudged | not) and ((.owners // []) | length) > 0 and ($item | startswith("row:")) then
          "nudge SHARED: \(.test) is quarantined on main under board row \($item[4:]); tell \(.owners | join(",")): do not gate again on it, merge main to take the quarantine; then: fleet-sessions mark \(.id) \"\(.fact)\""
        elif (.nudged | not) and ((.owners // []) | length) > 0 and ($item | startswith("board:")) then
          ($item[6:] | split(":")) as $b
          | "nudge SHARED: \(.test) is owned by board row \($b[1]) on \($b[0]), which dispatch starts; tell \(.owners | join(",")): do not gate again on it, merge main once it lands; then: fleet-sessions mark \(.id) \"\(.fact)\""
        elif (.nudged | not) and ((.owners // []) | length) > 0 then
          "nudge SHARED: \(.test) is owned by queue item \($item); tell \(.owners | join(",")): do not gate again on it, merge main once \($item) lands; then: fleet-sessions mark \(.id) \"\(.fact)\""
        else empty end )
  , ( (.sessions // [])[]
      | select(kept | not)
      | ((.own_asks // 0) > 0) as $ask
      | if close_nudge or (.bucket == "STALLED" and gateway_run) then empty
        elif (finished or (.bucket | IN("STALLED","CHAT"))) and (.nudged | not) then
          if ($ask | not) and ((.bucket == "STALLED" and sighted) or held) and (.session_id as $sid | $off | index($sid) | not)
          then "nudge \(.bucket): \(.target)\(ptag) \(.fact // "")\(say_tail)" else empty end
        elif .bucket == "NEEDS" and (.escalated | not) and (ask_wait | not) then
          "escalate \(.bucket): \(.target)\(ptag) \(.reason // ""); then: fleet-sessions escalate \(.session_id) \"\(.fact)\""
        elif needs_nudge and (.session_id as $sid | $off | index($sid) | not) then
          "nudge NEEDS: \(.target)\(ptag) \(.fact // "")\(say_tail)"
        else empty end )
  ' "$STATE_FILE")" || die "unreadable state document $STATE_FILE"
  # A hold the machine no longer needs is a GO decision, and a machine over budget with no
  # hold is a hold decision; both are the shepherd's step 1. So is a parked session on a CLEAR
  # machine with no hold: nothing else ever resumes it. A park that has an owner (its ledger
  # why) is left out: a budget park (why=budget) paged the human, who decides when it resumes, and
  # fleet-dispatch resumes its preempts (why=preempt) once their run units free and its PR waits
  # (why=pr) on the PR's merge, close or red head (unpark_pr_waits).
  # Only load holds count: a resource hold (bad RAM until a memtest) or a desktop claim is not
  # about load, so a CLEAR machine is no reason to lift it (ar-2605).
  local verdict holds parked owned
  verdict="$(fleet-assess 2>/dev/null | sed -n 's/^verdict: \([A-Z]*\).*/\1/p')"
  # Every machine, not only this one: a host over its busy mark, or an agent host with a unit
  # outside its CPU cap (home-config agent-host-budget), is a pace line of its own, cut to the
  # hosts so the line stays the same while they do (a skip matches its text, so NOT live and NOT deployed are two lines); the numbers and
  # units are in `fleet-assess --fleet`, which the pace check reads.
  local fleet
  if ! fleet="$(fleet-assess --fleet 2>/dev/null)"; then
    fleet="$(sed -nE 's/^(fleet: OVER [^(]*[^ (]) \(.*/pace: \1/p; s/^(cap: [^ ]+ NOT (live|deployed)).*/pace: \1/p' <<<"$fleet")"
    [ -z "$fleet" ] || out+="${out:+$'\n'}$fleet"
  fi
  holds="$(agent-hold list --kind load 2>/dev/null | cut -f1 | paste -sd, -)"
  # A hold past its --until (every hold by: human has one) is over whatever the verdict: check and
  # list already read it free, and its release restores what it lowered and removes the file.
  local ended; ended="$(agent-hold list --expired 2>/dev/null | cut -f1 | paste -sd, -)"
  [ -z "$ended" ] || out+="${out:+$'\n'}pace: ended hold $ended (past its until); then: agent-hold release each"
  # `restore` is fleet-dispatch restore's own: it wakes its next batch on CLEAR and lifts the hold
  # itself once none waits, so a CLEAR under it is that pacer's turn, not a go for this pass.
  local lift; lift="$(tr , '\n' <<<"$holds" | grep -vx restore | paste -sd, -)"
  if [ -n "$lift" ] && [ "$verdict" = CLEAR ]; then
    out+="${out:+$'\n'}pace: hold $lift while the machine reads CLEAR"
  elif [ -z "$holds" ] && [ "$verdict" = HOLD ]; then
    # FLEET_SHEPHERD_URGENT_RE matches this text: reword both together.
    out+="${out:+$'\n'}pace: machine reads HOLD with no hold set"
  elif [ -z "$holds" ] && [ "$verdict" = CLEAR ]; then
    # The pace line owns only why=park parks (a missing why is a park); any other why's owner resumes it.
    local f; owned=""
    for f in "$PARKED_DIR"/*; do
      [ -f "$f" ] && owned+="$(awk -F= '$1=="why"{w=$2} $1=="target"{t=$2} END{if (w!="" && w!="park") print t}' "$f")"$'\n'
    done
    parked="$(jq -r --arg owned "$owned" "$KEPT_JQ$PANE_TAG_JQ"'
      ($owned | split("\n")) as $owned
      | [(.sessions // [])[] | select(.bucket == "PARKED" and (kept | not)
          and (.target as $t | $owned | index($t) | not))
        | "\(.target)\(ptag)"] | join(", ")' "$STATE_FILE" 2>/dev/null)"
    [ -z "$parked" ] || out+="${out:+$'\n'}pace: parked $parked while the machine reads CLEAR with no hold; then: claude-acct unpark each"
  fi
  local b
  b="$(blocked_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  b="$(limit_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  b="$(overdue_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  b="$(landing_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  b="$(critical_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  b="$(improve_due)"
  [ -z "$b" ] || out+="${out:+$'\n'}$b"
  # Shared faults lead the sessions: on 2026-10-29 passes moved sessions for 8 hours of a gate stall.
  b="$(findings_due)"
  [ -z "$b" ] || out="$b${out:+$'\n'}$out"
  # Infra leads: on 2026-10-31 eight hours of passes moved sessions and never named the disk.
  b="$(infra_due)"
  [ -z "$b" ] || out="$b${out:+$'\n'}$out"
  [ -n "$out" ] || return 1
  printf '%s\n' "$out"
}

# findings_due -> a line per open finding that wants a decision and has not gone out. Report-class
# findings are not due, and a finding on one sample is not either: on 2026-11-01 throughput-drop
# fired once on a morning of sessions still starting, and cleared on the next sample. The ledger
# key holds the class, so a finding promoted from shepherd to human is news.
findings_due() {
  local rows id key text
  rows="$(fleet-bench findings --json 2>/dev/null)" || {
    echo "finding: fleet-bench findings unreadable, so shared faults are unread"
    return 0
  }
  [ -n "$rows" ] || return 0
  while IFS=$'\t' read -r id key text; do
    [ "$(sed -n 's/^escalated: //p' "$LEDGER/$id" 2>/dev/null)" = "$key" ] && continue
    printf 'finding %s; then: fleet-sessions escalate %s "%s"\n' "$text" "$id" "$key"
  done < <(jq -r 'select(.decision_class != "report" and .epoch > .episode)
    | [("finding-\(.rule)-\(.scope)" | gsub("/"; "-")), "\(.fact) \(.decision_class)",
       "\(.decision_class): \(.rule) \(.scope): \(.conclusion)" + (if (.cost // "") != "" then " (\(.cost))" else "" end)]
    | @tsv' <<<"$rows")
}

# improve_due -> one line for the KPI furthest past its threshold that no live row owns
# (`fleet-triage improve`), so a pass files a defined row with a check, or claims the row or plan
# that already owns it. The line carries no measured value, so its due_key holds still while the
# number moves. Silent when fleet-bench fails: findings_due already names it unreadable.
improve_due() {
  local pick
  pick="$(fleet-triage improve --json 2>/dev/null)" || return 0
  [ -n "$pick" ] || return 0
  jq -r '"improve: \(.kpi) past \(.bound) \(.threshold), no live row"
    + (if .last then ", last \(.last.subject) \(.last.verdict)" else "" end)
    + "; then: fleet-triage improve file \(.kpi) \"<defined fix>\", or claim \(.kpi) <id> when a row or plan already owns it"' \
    <<<"$pick" 2>/dev/null || true
}

# overdue_due -> a line per session whose `overdue` verdict is set (fleet-sessions overdue_of holds the
# rule: twice its fleet-bench estimate and at least FLEET_OVERDUE_MIN, not while a landing wait or a queue
# gate holds it, on the session running the phase) and that can take a nudge now: WORKING, or NEEDS
# carrying on past its question, not mid-turn (activity busy), not kept (KEPT_JQ). No other line looks at a
# WORKING row: on 2026-11-03 agent-53 sat 22h at 0/4 and agent-8 at 1/8 and no pass named either. The
# fact is the phase, so it is nudged once; once the nudge is escalate_min old (a phase-length, at least
# the floor) and the phase has not moved, it goes to the human, once.
overdue_due() {
  local now sid key line ref esc at gone
  # The verdict needs both fleet-bench's phase ages and the rule itself; a failure of either is named.
  gone="$(jq -r '(.unreadable // []) | map(select(. == "fleet-bench eta" or . == "overdue verdicts")) | join(" and ")' "$STATE_FILE" 2>/dev/null)"
  if [ -n "$gone" ]; then
    echo "overdue: $gone unreadable, so no phase is checked for overdue"
    return 0
  fi
  now="$(date +%s)"
  while IFS=$'\t' read -r sid key line ref; do
    esc="$(sed -n 's/^escalated: //p' "$LEDGER/$sid" 2>/dev/null)"
    [ "$esc" = "$key" ] && continue
    if [ "$(sed -n 's/^fact: //p' "$LEDGER/$sid" 2>/dev/null)" = "$key" ]; then
      at="$(date -d "$(sed -n 's/^at: //p' "$LEDGER/$sid" 2>/dev/null)" +%s 2>/dev/null)" || continue
      [ $(( (now - at) / 60 )) -ge "${line%%$'\x1f'*}" ] || continue
      printf 'escalate overdue: %s, nudged and not moved; then: fleet-sessions escalate %s "%s"\n' "${line#*$'\x1f'}" "$sid" "$key"
    elif [ "$ref" != - ]; then
      # A worker's session: say types the message and marks the key once it was sent (SAY_JQ).
      printf 'overdue: %s; then: fleet-shepherd say %s --fact "%s" "<the nudge>"\n' "${line#*$'\x1f'}" "$ref" "$key"
    else
      printf 'overdue: %s; then: fleet-sessions mark %s "%s"\n' "${line#*$'\x1f'}" "$sid" "$key"
    fi
  done < <(jq -r "$KEPT_JQ$PANE_TAG_JQ$SAY_JQ"'
    (.sessions // [])[]
    | select(.overdue != null and .activity != "busy" and (kept | not)
             and (.bucket == "WORKING" or (.bucket == "NEEDS" and ((.reason // "") | endswith("carrying on")))))
    | .overdue as $v
    | [.session_id, "overdue \($v.phase)",
       "\($v.escalate_min)\u001f\(.target)\(ptag) \($v.phase) '"'"'\($v.name)'"'"' open \($v.age_min)m, expected \($v.expected_min)m (\($v.basis // "-"))",
       (if (.host // "") == "" then "-" else say_ref end)]
    | @tsv' "$STATE_FILE" 2>/dev/null)
}

# landing_due -> a line per project whose longest landing wait (fleet-sessions' wait_min: how long a
# session's oldest queue gate has run) is FLEET_SHEPHERD_LANDING_WAIT_MIN or more, with how many of its
# sessions wait their turn and how many PRs carry the landing-queue label (landing_queue). overdue_due
# leaves these rows out, so without this a multi-hour wait behind a stuck slot holder is named by no
# line (ar-2525). A kept session is the human's, as in overdue_due. The line is keyed by its project
# alone (due_key): a skip holds while the queue stays slow, not until the head waiter changes. A session
# belongs to the project of the worktree its gate runs in (wait_project), not of its window: a unity-core-playground
# PR gated from a dotfiles window is a unity-core-playground wait (ar-9013), as is one a unity-core session lands by
# `agent-land --repo` from its own worktree (ar-10111). The queue depth (landing_queue) and the slot holders
# (landing_slot) are those of the repo the gate lands in, so the line names who holds that repo's slot.
landing_due() {
  # bounded: a numeric setting
  jq -r --argjson min "$FLEET_SHEPHERD_LANDING_WAIT_MIN" "$KEPT_JQ$PANE_TAG_JQ"'
    [(.sessions // [])[] | select(.bucket != "PARKED" and .wait_min != null
                                  and (kept | not))]
    | group_by(.wait_project // .project // "-")[]
    | max_by(.wait_min) as $l
    | select($l.wait_min >= $min)
    | ([.[] | .landing_queue | numbers] | max) as $d
    | (first(.[] | .landing_slot | arrays | select(length > 0)) // null) as $s
    | "landing: \($l.wait_project // $l.project // "-") longest wait \($l.target)\($l | ptag)"
      + (if $l.wait_repo != null then (if $l.wait_pr != null then " PR \($l.wait_repo)#\($l.wait_pr)" else " gate in \($l.wait_repo)" end)
         elif $l.wait_pr != null then " PR #\($l.wait_pr)"
         elif ($l.pr // "-") != "-" then " PR #\($l.pr)" else "" end) + " \($l.wait_min)m"
      + ", \(length) waiting their landing turn"
      + (if $s != null then ", \($s | map("#" + .) | join(", ")) in the landing slot" else "" end)
      + (if $d != null then ", \($d) PRs in the landing queue" else "" end)
      + "; then: read what holds the landing slot and its session; when it is moving, fleet-shepherd skip this line naming it"' \
    "$STATE_FILE" 2>/dev/null || true
}

# critical_due -> a line per session whose held PR is the critical path of #high or #urgent rows (fleet-sessions'
# `critical`: rows gated #after/ on its item's row, and its place for the slot), once it has waited
# FLEET_SHEPHERD_CRITICAL_MIN: its queue gate's wait (wait_min, "waited"), else how long the session has been idle
# ("idle"): a PR with no gate driving it has no measured wait, and the store keeps no label time. Its bucket reads WORKING (a queue gate, or
# "waiting on the landing queue"), so without this the rows behind it are named by no line (ar-3761: on 2026-11-19
# P1 #2935 read WORKING while ucp-2712 waited 5h). The bump names the PR body's `Item:` slug (`critical.item`, the one gate-line.py
# seats the PR by), else the session's item. A PR the slot refused (`behind the slot holder #H`, ar-3596) points
# at #H, since its own landing cannot move until #H lets go. An item already urgent (`critical.item_priority`) gets no bump, a no-op
# two passes ran as the answer and left the line standing (ar-10113, 2026-12-17): the takeover, or a skip once it moves. A kept session is the human's. Keyed by target and PR (due_key),
# so the line holds while its place moves.
critical_due() {
  # bounded: a numeric setting
  jq -r --argjson min "$FLEET_SHEPHERD_CRITICAL_MIN" "$KEPT_JQ$PANE_TAG_JQ"'
    (.sessions // [])[] | select(.critical != null and .bucket != "PARKED" and (kept | not))
    | (.wait_min // .idle_min // 0) as $w | select($w >= $min)
    | .critical.place as $p
    | "critical: \(.target)\(ptag) PR #\(.pr) \($p), \(if .wait_min != null then "waited" else "idle" end) \($w)m; \(.critical.rows | join(", ")) wait on it; then: "
      + (if ($p | test("^(about|waiting)")) and .critical.item_priority == "urgent" then
           "\(.critical.item // .item.slug // "its item") is already urgent, so a bump moves nothing: read what holds the landing slot; if it is not moving, take its landing over from its worktree, and when it is moving, fleet-shepherd skip this line naming it"
         elif ($p | test("^(about|waiting)")) then
           "agent-queue bump \(.critical.item // .item.slug // "<its item>") urgent (gate-line.py seats an urgent item first from its next poll; read the place next pass), or take its landing over from its worktree"
           + (if (.critical.item // null) != null and (.item.slug // null) != null and .critical.item != .item.slug
              then " (the PR body'"'"'s Item: line names \(.critical.item), not this session'"'"'s item \(.item.slug), so the bump targets the PR'"'"'s)" else "" end)
         elif ($p | test("^behind the slot holder #")) then
           "read #\($p | capture("#(?<h>[0-9]+)$").h), the PR whose landing slot refused this one: if it is not moving, take its landing over from its worktree; the refused PR runs its Checks again once it lets go"
         else "read what holds the slot; if it is not moving, take its landing over from its worktree" end)' \
    "$STATE_FILE" 2>/dev/null || true
}

# limit_due -> what a pass moves off an account that is out of usage. Each account whose published
# verdict says capped (`room.capped` in `claude-acct room --json`: its week or 5h window spent, or for
# `gateway` the team budget) gets a line per live session on it: an idle one moves to the account
# that answer picks (the best with room), one in a dialog is listed for the human, and a busy one or one with
# shells running waits for a later pass (a move would stop its gate or test). No room anywhere is
# one line per capped account, for the human. A session the account read does not cover (its
# account unread, or not in the row) still gets the pane line: only the pane says it stopped. An
# escalated row is left out of the pane line, since that is where a pass puts one no account has
# room for, and only the human can add room; so is a row waiting on its own ask (ask_wait), which the human answers.
limit_due() {
  local rows capped room_name target pane host server move account re
  # One ask: room --json exits 1 or 2 when no account has room, and still prints every verdict.
  rows="$(claude-acct room --json 2>/dev/null)"
  # A session on the gateway is on no account (agent-panel names it `gateway`), and every key it can
  # run on spends inside the team budget, so a spent team is that name out of usage.
  capped="$(jq -c '[(.accounts // [])[] | select(.room.capped) | .name]
    + (if any((.sources // [])[]; .kind == "litellm-team" and .room.capped) then ["gateway"] else [] end)' <<<"${rows:-null}" 2>/dev/null)" || capped='[]'
  room_name="$(jq -r '.pick // empty' <<<"${rows:-null}" 2>/dev/null)"
  if [ "${capped:-[]}" != '[]' ]; then
    jq -r --slurpfile capped <(printf '%s\n' "$capped") --arg room "$room_name" "$KEPT_JQ$PANE_TAG_JQ$MOVE_JQ"'
      (.sessions // []) | map((.account // "") as $a
        | select((kept | not) and ($capped[0] | index($a)) != null))
      | (.[] | select(.activity == "idle" and $room != "")
             | "limit: \(.target)\(ptag) idle on \(.account), out of usage; then: \(move_cmd) --to \($room)"),
        (.[] | select(.activity == "waiting")
             | "limit: \(.target)\(ptag) on \(.account), out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it"),
        (if $room == "" then group_by(.account)[] | select(any(.activity == "idle"))
           | "limit: \(.[0].account) is out of usage and no account has room; then: tell the human once (\(length) live on it), and fleet-shepherd skip it"
         else empty end)' "$STATE_FILE" 2>/dev/null
  fi
  while IFS=$'\t' read -r target pane move account; do
    re="$LIMIT_RE"
    [ "$account" = gateway ] && re="$re|$GATEWAY_LIMIT_RE"
    # A worker's pane is read on the worker (pane_run, the ssh path say uses): its target's
    # <host>@<server> names no tmux server here, so the read failed and the row got no line (ar-8762).
    host="$(pane_host "$target")"; server="$(pane_server "$target")"
    [ "$host" = - ] || pane_lib || continue
    grep -qiE "$re" <<<"$(pane_run "$host" tmux ${server:+-L "$server"} capture-pane -p -t "$pane" 2>/dev/null \
      | grep -v '^[[:space:]]*$' | tail -n 6)" || continue
    if [ "$account" = gateway ] && [ -n "$room_name" ]; then
      echo "limit: $target [$pane] stopped on its gateway budget; then: $move --to $room_name"
    else
      echo "limit: $target [$pane] stopped on the usage limit"
    fi
  # bounded: a numeric setting
  done < <(jq -r --argjson idle "$FLEET_SHEPHERD_LIMIT_IDLE" --slurpfile capped <(printf '%s\n' "${capped:-[]}") "$KEPT_JQ$ASK_WAIT_JQ$MOVE_JQ"'(.sessions // [])[]
    | select(kept | not)
    | select((.account // "") as $a | ($capped[0] | index($a)) == null)
    | select(((.idle_min // 0) | tonumber? // 0) >= $idle and (.escalated | not) and (ask_wait | not) and (.pane // "") != "")
    | [.target, .pane, move_cmd, (.account // "")] | @tsv' "$STATE_FILE" 2>/dev/null)
}

# blocked_sample: rotate the blocked rows, so each pass compares itself with the one before.
# Only `run` calls it; `due` reads the two files as they are.
blocked_sample() {
  [ ! -e "$BLOCKED" ] || mv -f "$BLOCKED" "$BLOCKED.prev"
  fleet-assess --blocked > "$BLOCKED" 2>/dev/null || true
}

# blocked_due -> a `blocked:` line per process stuck on I/O in this pass and the last one. One
# sample alone is not enough: an editor reading a font is in D for a moment. Fifteen minutes
# stuck is a walk of a network share or a hung mount (2026-10-29, three searches from `/`).
# The time on the line is the gap between the two samples (a file's mtime: mv keeps the older
# one), the most D time that is known: a process could be in D at both and in S between them, so
# the line says "at two samples", never "for". The process age in fleet-assess's row is not it: a
# daemon up 18h caught in D twice read "for 1092m" (ar-3070). Whether to act is the skill's call
# on what the process is (fleet-pace: kill a recursive search, report anything else).
blocked_due() {
  [ -s "$BLOCKED" ] && [ -s "$BLOCKED.prev" ] || return 0
  local gap=$(( ($(stat -c %Y "$BLOCKED" 2>/dev/null || echo 0) - $(stat -c %Y "$BLOCKED.prev" 2>/dev/null || echo 0)) / 60 ))
  awk -F'\t' -v gap="$gap" 'NR == FNR { seen[$1] = 1; next }
    ($1 in seen) { printf "blocked: pid %s %s, %s threads on I/O at two samples %sm apart, %s session %s (%s), open %s\n", $1, $4, $2, gap, $5, $6, $7, $9 }' \
    "$BLOCKED.prev" "$BLOCKED"
}

# infra_now -> a line when the cluster itself is red or cannot be read: `nodes` at 1 or more (its
# rule reports 1 for any NotReady node and never 2), or any other k3s component but `watches` at 2
# (down; a warn holds nothing, as with the domain rollup this replaced). Unreadable counts:
# Prometheus ran on the node that filled, so silence here is what the outage looked like.
# The watches component is left out on purpose: a watch alone (trivy criticals, a failing
# cluster-janitor) turned the domain red and held cluster work while every node answered (ar-1608).
# A k3s watch trip holds no cluster work at any severity: its red item owns it (fix-red), and a high
# or urgent one also reaches the shepherd as its own `watch:` line (infra_sample).
infra_now() {
  local json kind red
  # shellcheck source=/dev/null
  . "${PROM_LIB:-$HOME/.local/lib/prom.sh}" 2>/dev/null || { echo "infra: no Prometheus reader"; return 0; }
  json="$(prom_q 'cc:component_status{domain="k3s"}')" || { echo "infra: Prometheus not answering"; return 0; }
  IFS=$'\t' read -r kind red < <(jq -r '[(.data.result // [])[] | select(.metric.component != "watches")]
    | if length == 0 then "none\t"
      else "read\t" + (map((.metric.component // "unnamed") as $c | (.value[1] | tonumber? // 2) as $v
          | select($v >= (if $c == "nodes" then 1 else 2 end)) | $c) | unique | join(", ")) end' <<< "$json" 2>/dev/null)
  case "$kind" in
    read) [ -z "$red" ] || echo "infra: k3s $red red" ;;
    none) echo "infra: no k3s component series" ;;
    *) echo "infra: Prometheus answer unreadable" ;;
  esac
}

# ghost_candidates -> "<owner/repo> <run id>" for each GitHub run the runner exporter lists as stuck
# (queued with no jobs, `waiting{stuck="true"}`, whose value is its age) for GHOST_AGE_H or more, once
# each: a run has a series per workflow job name. Exit 2 when the exporter cannot be read.
ghost_candidates() {
  local json
  # shellcheck source=/dev/null
  . "${PROM_LIB:-$HOME/.local/lib/prom.sh}" 2>/dev/null || return 2
  json="$(prom_q "github_actions_job_waiting{stuck=\"true\",forge=\"github\"} >= $((FLEET_SHEPHERD_GHOST_AGE_H * 3600))")" || return 2
  jq -r '.data.result[] | (.metric.url // "") | capture("github\\.com/(?<slug>[^/]+/[^/]+)/actions/runs/(?<id>[0-9]+)")? | "\(.slug) \(.id)"' <<<"$json" | sort -u
}

# ghost_check <owner/repo> <run id> -> the run's age in hours when GitHub says it is still queued, was
# made GHOST_AGE_H or more ago and has no job; else why it is no ghost, exit 1. Exit 2 when GitHub
# cannot be read, so the run is asked about again next time rather than judged.
ghost_check() {
  local run status created age jobs
  run="$(gh api "repos/$1/actions/runs/$2" --jq '[.status, .created_at] | @tsv' 2>/dev/null)" || { echo "run unreadable"; return 2; }
  IFS=$'\t' read -r status created <<<"$run"
  [ "$status" = queued ] || { echo "status $status"; return 1; }
  created="$(date -d "$created" +%s 2>/dev/null)" || { echo "no created_at"; return 2; }
  age=$(( ($(date +%s) - created) / 3600 ))
  [ "$age" -ge "$FLEET_SHEPHERD_GHOST_AGE_H" ] || { echo "queued ${age}h"; return 1; }
  jobs="$(gh api "repos/$1/actions/runs/$2/jobs" --jq .total_count 2>/dev/null)" || { echo "jobs unreadable"; return 2; }
  [ "$jobs" = 0 ] || { echo "$jobs jobs"; return 1; }
  echo "${age}h"
}

# ghost_judged <run url> <live> -> exit 0 when the run was judged in the last GHOST_AGE_H hours and that
# verdict still stands: any verdict in a dry run, and any but would-cancel and cancel-failed once
# cancels are on (<live> is 1; undeletable stands, so a run GitHub will not delete is held), so the first live run
# ends what the dry runs found. A run is asked about at most once a GHOST_AGE_H, which
# keeps GitHub calls to the new ghosts and each kept run's log to a line a day.
ghost_judged() {
  [ -s "$GHOSTS" ] || return 1
  awk -F'\t' -v u="$1" -v since="$(( $(date +%s) - FLEET_SHEPHERD_GHOST_AGE_H * 3600 ))" -v live="${2:-0}" '
    $3 == u { t = $1; v = $2 }
    END { exit !(t >= since && !(live == 1 && (v == "would-cancel" || v == "cancel-failed"))) }' "$GHOSTS"
}

# ghost_last <run url> -> the run's last verdict in GHOSTS, or nothing.
ghost_last() { awk -F'\t' -v u="$1" '$3 == u { v = $2 } END { print v }' "$GHOSTS" 2>/dev/null; }

# A ghost run is the reaper's to end: nothing else ever finishes it, and Alerts shows it high until
# someone does. A dry run (runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL at 0, or unreadable) logs what it would do. GitHub's cancel is tried
# first; a run it refuses as not cancellable (HTTP 409; a ghost often is) gets force-cancel, the
# API's call for a run that no longer answers cancel. A run force-cancel refuses as not cancellable
# too is deleted, the one call left that ends it: a ghost has no job and no log to lose (2026-11-24:
# GitHub answered both cancels on 26 ghosts with HTTP 409; the human chose delete, ask 44Ljyz). A
# delete cannot be undone, so GitHub is asked again just before it: a run that took a job or left
# the queue is kept, and one GitHub does not answer about is asked again next run. The log says
# which call ended a run. A delete GitHub answers with HTTP 403 "Could not delete the workflow run" ends the API's options (2026-11-27: 23
# ghosts, ask VBMlNu: hold): the verdict is undeletable, which counts as judged, so the run is asked
# about once a GHOST_AGE_H instead of every run, and only GitHub support can clear it. Any other
# refusal (auth, scope, rate limit: also a 403), or any other refused delete, is cancel-failed with GitHub's answer in
# its verdict, and tried again next run, logged once.
cmd_ghost_runs() {
  local cand slug id url why rc verdict out refusal unread=""
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  # The one home of the switch is the setting (its default the conf line, a live override over it), so
  # a hand run reads what the timer run reads. settings_get names a bad value on stderr and prints none.
  ghost_live="$(settings_get runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL)"
  case "$ghost_live" in
    0|1) ;;
    *) echo "ghost-runs: runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL is unreadable (not 0 or 1), so this is a dry run"
       ghost_live=0 ;;
  esac
  cand="$(ghost_candidates)" || { echo "ghost-runs: the runner exporter is unreadable, so no run was judged"; return 1; }
  while read -r slug id; do
    [ -n "$id" ] || continue
    url="https://github.com/$slug/actions/runs/$id"
    ! ghost_judged "$url" "$ghost_live" || continue
    why="$(ghost_check "$slug" "$id")"; rc=$? refusal=""
    case $rc in
      0)
        if [ "$ghost_live" != 1 ]; then verdict=would-cancel
        elif out="$(gh api -X POST "repos/$slug/actions/runs/$id/cancel" 2>&1 >/dev/null)"; then verdict=cancelled
        elif [[ "$out" != *"HTTP 409"* ]]; then verdict=cancel-failed
        elif out="$(gh api -X POST "repos/$slug/actions/runs/$id/force-cancel" 2>&1 >/dev/null)"; then verdict=force-cancelled
        elif [[ "$out" != *"HTTP 409"* ]]; then verdict=cancel-failed out="force-cancel: $out"
        else
          why="$(ghost_check "$slug" "$id")"; rc=$?
          case $rc in
            0) if out="$(gh api -X DELETE "repos/$slug/actions/runs/$id" 2>&1 >/dev/null)"; then verdict=deleted
               elif [[ "$out" == *"HTTP 403"* && "$out" == *"Could not delete the workflow run"* ]]; then verdict=undeletable out="delete: $out"
               else verdict=cancel-failed out="delete: $out"
               fi ;;
            1) verdict=kept ;;
            *) unread+=" $url ($why)"; continue ;;
          esac
        fi
        # GitHub's last refusal goes in the ledger, the verdict line and the first log line, so a run
        # that keeps failing names its cause: 822 cancel-failed lines on 16 runs carried none (ar-244).
        if [ "$verdict" = cancel-failed ] || [ "$verdict" = undeletable ]; then
          refusal="${out//[$'\t\r\n']/ }" refusal="${refusal:-no answer from gh}" refusal="${refusal:0:200}"
        fi ;;
      1) verdict=kept ;;
      *) unread+=" $url ($why)"; continue ;;
    esac
    # A cancel is an act, so the rundown carries it as sweep-cancel's does, a failed one once; a
    # verdict alone stays in GHOSTS.
    case $verdict in
      cancelled|force-cancelled) cmd_log "ghost run $url: $verdict, queued $why with no jobs" ;;
      deleted) cmd_log "ghost run $url: deleted, queued $why with no jobs; cancel and force-cancel answered HTTP 409" ;;
      undeletable) [ "$(ghost_last "$url")" = undeletable ] || cmd_log "ghost run $url: undeletable, queued $why with no jobs ($refusal); only GitHub support can clear it, asked again in ${FLEET_SHEPHERD_GHOST_AGE_H}h" ;;
      cancel-failed) [ "$(ghost_last "$url")" = cancel-failed ] || cmd_log "ghost run $url: cancel-failed, queued $why with no jobs ($refusal); tried again each run" ;;
    esac
    printf '%s\t%s\t%s\t%s\n' "$(date +%s)" "$verdict" "$url" "$why${refusal:+; $refusal}" >> "$GHOSTS"
    echo "ghost-runs: $verdict $url ($why${refusal:+; $refusal})"
  done <<<"$cand"
  # One line for every run GitHub did not answer about: none is judged, each is asked again next run.
  [ -z "$unread" ] || echo "ghost-runs: GitHub did not answer, asked again next run:$unread"
}

# sweep_holder <pool> -> "<owner/repo> <run id> <branch> <held> <busy>" for the workflow_dispatch run
# on a sweep/* branch holding more than half the busy runners running the pool's kind of job, or
# nothing. Read from the runner exporter: github_runner_state (one series per runner, the job's url
# carrying the run) kept where ci_runner_job's kind is the pool, so the job's kind is the exporter's
# and no label mapping is copied here. A runner row is never keyed by its job's kind: a slot that
# takes unity, light and heavy runs any of them.
sweep_holder() {
  local json
  # shellcheck source=/dev/null
  . "${PROM_LIB:-$HOME/.local/lib/prom.sh}" 2>/dev/null || return 2
  json="$(prom_q "github_runner_state{state=\"running\"} and on (name) label_replace(ci_runner_job{kind=\"$1\"}, \"name\", \"\$1\", \"runner\", \"(.+)\")")" || return 2
  jq -r '.data.result | length as $busy
    | map(.metric | select(.event == "workflow_dispatch" and ((.branch // "") | startswith("sweep/")))
        | ((.url // "") | capture("github\\.com/(?<slug>[^/]+/[^/]+)/actions/runs/(?<id>[0-9]+)")?) + {branch})
    | group_by(.id) | map({slug: .[0].slug, id: .[0].id, branch: .[0].branch, held: length})
    | (max_by(.held) // empty) | select(.held * 2 > $busy)
    | "\(.slug) \(.id) \(.branch) \(.held) \($busy)"' <<<"$json"
}

# A starved pool held by one failing sweep is the shepherd's to clear: a sweep reruns, a held pool
# costs hours. On 2026-11-05 7 of 8 frame-sweep shards failed over 7h on the razer slots while
# every pass paged instead. Failures come from the run's jobs, since a run GitHub reports as
# queued can hold running ones.
cmd_sweep_cancel() {
  local fact="${1:-}" pool holder slug id branch held busy jobs finished failed url
  [[ "$fact" =~ ^starved\ pool:([^\ ]+)\ @[0-9]+$ ]] || { echo "usage: fleet-shepherd sweep-cancel 'starved pool:<pool> @<episode>'" >&2; return 2; }
  pool="${BASH_REMATCH[1]}"
  holder="$(sweep_holder "$pool")" || { echo "sweep-cancel: the runner exporter is unreadable, so pool $pool stays"; return 1; }
  read -r slug id branch held busy <<<"$holder"
  [ -n "$id" ] || { echo "sweep-cancel: no sweep run holds most of pool $pool"; return 1; }
  jobs="$(gh api "repos/$slug/actions/runs/$id/jobs" --paginate -q '.jobs[] | select(.status == "completed") | .conclusion' 2>/dev/null)" \
    || { echo "sweep-cancel: run $id's jobs are unreadable, so it stays"; return 1; }
  finished="$(grep -c . <<<"$jobs")"; failed="$(grep -cx failure <<<"$jobs")"
  if ((failed * 2 <= finished)); then
    echo "sweep-cancel: run $id ($branch) holds $held of $busy $pool runners, but $failed of $finished finished jobs failed: it stays"
    return 1
  fi
  gh run cancel "$id" -R "$slug" >/dev/null 2>&1 || { echo "sweep-cancel: gh run cancel $id -R $slug failed"; return 1; }
  url="https://github.com/$slug/actions/runs/$id"
  fleet-bench respond "$fact" shepherd cancelled "$url" >/dev/null 2>&1 || true
  cmd_log "cancelled sweep run $id ($branch): it held $held of $busy $pool runners and $failed of $finished finished jobs failed"
  echo "cancelled $url: held $held of $busy $pool runners, $failed of $finished finished jobs failed"
  echo "tell the session on $branch: its sweep run $id was cancelled because it held pool $pool with $failed of $finished jobs failed; fix the failure before rerunning it"
}

cmd_infra() {
  local out
  out="$(infra_now)"
  [ -n "$out" ] || return 1
  printf '%s\n' "$out"
}

# infra_sample: this pass's cluster state and the Sentinel trips the shepherd hears: the high and
# urgent TRIP ones of `watch-companion-loop tripped`, which lists every red watch with its state, TRIP
# or ERROR (a probe that could not run: triage files no row for it, ar-3570). On 2026-11-04 the
# shepherd heard urgent only, so queue-starved (high) never reached it. Every other trip is owned by
# its fleet-triage triage red item, or by the human sheet on a human route, so it raises no line here.
# A watch whose `red` item is running or queued unheld has an owner, so it raises no line either; a
# held one does not, as no dispatch pass starts a held item. A watch with an unexpired
# quarantine (`watch-companion-loop quarantined`, in force only) is owned by the ask or row it names,
# so it raises none either until the quarantine ends (an `alert:` silence row names no watch, so it
# owns none; the call is bounded, as it asks Alertmanager too); then it is a due line like any red (ar-4585).
infra_sample() {
  local owned t
  owned=$({ agent-queue list --json 2>/dev/null | jq -r 'select(((" " + (.tags // "") + " ") | contains(" red ")))
    | select(.state != "queued" or (.hold // "") == "") | .task' \
    | while IFS= read -r t; do key_watch "$t" || true; done
    timeout 20 watch-companion-loop quarantined 2>/dev/null | cut -f1; })
  {
    infra_now
    watch-companion-loop tripped 2>/dev/null | awk -F'\t' -v owned="$owned" '
      BEGIN { n = split(owned, o, "\n"); for (i = 1; i <= n; i++) has[o[i]] = 1 }
      $3 != "ERROR" && ($2 == "high" || $2 == "urgent") && !($1 in has) { printf "watch: %s tripped (%s)\n", $1, $2 }'
  } > "$INFRA"
}

# infra_due -> the sampled lines. Like every due line, one stays due until a pass answers it (a
# fix, or `skip` with the why), so a standing red is answered once, not by every pass.
infra_due() {
  [ ! -s "$INFRA" ] || cat "$INFRA"
}

# shared_items -> {fact: owner} from $SHARED_ITEMS, as JSON for cmd_due.
shared_items() {
  [ -s "$SHARED_ITEMS" ] || { echo '{}'; return; }
  jq -Rn '[inputs | split("\t") | select(length == 2) | {(.[0]): .[1]}] | add // {}' "$SHARED_ITEMS"
}

# check: the refresh and gate a pass starts with, shared by the runner and a fleet-lead pass.
# Exit 1 is nothing to move. Exit 2 is a document it could not refresh or read, which is not
# a quiet fleet.
cmd_check() {
  require_table
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  state_refresh "$STATE_FILE" || { echo "$NAME: could not refresh the state document" >&2; return 2; }
  blocked_sample
  infra_sample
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
