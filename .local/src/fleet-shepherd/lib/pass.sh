# shellcheck shell=bash
# fleet-shepherd lib/pass.sh: The scheduled pass in its tmux pane: the run, open, passes, stats and stuck subcommands, launching, scoring, replacing and pricing a pass.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# publish <verdict> <detail>: the run's outcome, and the pass it started as the runner's item, so
# `agentctl status shepherd` names it (each run clears the item).
publish() {
  local id
  { read -r id _; } 2>/dev/null < "$PASS" || true
  [ -z "${id:-}" ] || agentctl report --name "$NAME" "item=pass ${id:0:8}: $ATTACH" >/dev/null 2>&1 || true
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  proof_outcome "$NAME" "$1" "$2" 2>/dev/null || true
}

# pass_entry <id> -> the registry file of the live claude holding session <id>; exit 1 when none.
pass_entry() {
  local f pid
  for f in "$HOME/.claude/sessions"/*.json; do
    grep -qF "\"$1\"" "$f" 2>/dev/null && [ "$(jq -r '.sessionId // empty' "$f" 2>/dev/null)" = "$1" ] || continue
    pid="$(jq -r '.pid // empty' "$f")"
    [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null || continue
    echo "$f"
    return 0
  done
  return 1
}

# pass_status <id> -> the session's claude status (idle, busy, shell, waiting), or gone.
pass_status() {
  local f
  if f="$(pass_entry "$1")"; then jq -r '.status // "idle"' "$f"; else echo gone; fi
}

# pass_place <id> [recorded pane] -> "<pane>\t<session>\t<window index>\t<window name>\t<dead 0|1>"
# on $SERVER; exit 1 when the pass has no pane there. Identity is the pane, never the window name:
# hub resumed a pass on 2026-11-04 in a window named by its session id, and every surface read
# "no pass running". The registry's `tmux` field (<session>:@<window>.%<pane>) follows a resume.
# Its session has to match, because pane ids are per server and it does not name one.
# list-panes, because display-message falls back to another pane when its target is gone.
pass_place() {
  local f at="" panes row
  panes="$(tmux -L "$SERVER" list-panes -a -F "#{pane_id}"$'\t'"#{session_name}"$'\t'"#{window_index}"$'\t'"#{window_name}"$'\t'"#{pane_dead}" 2>/dev/null)"
  f="$(pass_entry "$1")" && at="$(jq -r '.tmux // empty' "$f")"
  if [ -n "$at" ]; then
    row="$(awk -F'\t' -v p="%${at##*%}" -v s="${at%%:*}" '$1 == p && $2 == s' <<<"$panes")"
    [ -z "$row" ] || { echo "$row"; return 0; }
  fi
  [ -n "${2:-}" ] || return 1
  row="$(awk -F'\t' -v p="$2" '$1 == p' <<<"$panes")"
  [ -n "$row" ] && echo "$row"
}

pass_transcript() {
  local f
  for f in "$HOME/.claude/projects"/*/"$1.jsonl"; do [ -e "$f" ] && { echo "$f"; return 0; }; done
  return 0
}

# talking <id> -> 0 when the human typed into the pass in the last lease window. The pass's own
# prompt is the first human-origin entry, so it never counts; tool results carry no origin.
talking() {
  local at
  at="$(last_human_epoch "$1" 2)" || return 1
  [ $(( $(date +%s) - at )) -lt $(( FLEET_SHEPHERD_LEASE_MIN * 60 )) ]
}

# last_human_epoch <id> <first entry to count> -> the epoch of the human's last turn in the session's
# transcript, exit 1 with none. A pass skips entry 1 (its own prompt); a hand-started session counts it.
last_human_epoch() {
  local tp at
  tp="$(pass_transcript "$1")"
  [ -n "$tp" ] || return 1
  at="$(jq -r "$JQ_TURNS"' select(human) | .timestamp' "$tp" 2>/dev/null | tail -n +"$2" | grep . | tail -n 1)"
  # Checked first: `date -d ""` is midnight today, which read as talking for a lease after it.
  [ -n "$at" ] && date -d "$at" +%s 2>/dev/null
}

# nudge_held_off -> the JSON array of session ids a nudge line waits on (ar-1576, 2026-11-10: three
# passes sent one hand-started session the plan-finished nudge in minutes, the human still in it):
# the human typed into the session in the last FLEET_SHEPHERD_LEASE_MIN, or it was sent any nudge in
# the last FLEET_SHEPHERD_NUDGE_GAP_MIN. Only a row a nudge line could name is read; a remote
# session has no local transcript, so only the gap holds it.
nudge_held_off() {
  local sid at t now held=""
  now="$(date +%s)"
  while read -r sid; do
    [ -n "$sid" ] || continue
    at="$(last_human_epoch "$sid" 1)" && [ $((now - at)) -lt $((FLEET_SHEPHERD_LEASE_MIN * 60)) ] && { held+="$sid"$'\n'; continue; }
    # The newest claim, not the last line: store-sync merges two machines' lines as a union, so order is not time.
    at=0
    while read -r t; do
      t="$(date -d "$t" +%s 2>/dev/null)" && [ "$t" -gt "$at" ] && at="$t"
    done < <([ -r "$LEDGER/nudges.jsonl" ] && jq -R --arg s "$sid" 'fromjson? | select(.kind == "nudge" and .sid == $s) | .at' -r "$LEDGER/nudges.jsonl" 2>/dev/null)
    [ "$at" -gt 0 ] && [ $((now - at)) -lt $((FLEET_SHEPHERD_NUDGE_GAP_MIN * 60)) ] && held+="$sid"$'\n'
  done < <(jq -r --argjson needs_min "$FLEET_SHEPHERD_NEEDS_NUDGE_MIN" "$FIN_JQ$KEPT_JQ$CLOSE_NUDGE_JQ$HELD_JQ$NEEDS_NUDGE_JQ"'(.sessions // [])[]
    | select(kept | not) | select(close_nudge | not)
    | select(needs_nudge or ((finished or (.bucket | IN("STALLED","CHAT"))) and (.nudged | not)
        and (.own_asks // 0) == 0 and (.bucket == "STALLED" or held)))
    | .session_id' "$STATE_FILE" 2>/dev/null)
printf '%s' "$held" | jq -Rsc 'split("\n") | map(select(. != ""))'
}

# conversation <id> <since epoch> -> what the human said to the pass after <since> and what it
# answered, oldest first, the answer being the last thing it wrote before their next turn. It
# starts at the human's first turn: the pass's own prompt, the first human-origin entry, and the
# sweep it runs from it are left out, so a pass nobody talked to has no conversation.
conversation() {
  local tp
  tp="$(pass_transcript "$1")"
  [ -n "$tp" ] || return 0
  jq -rs --argjson since "$2" "$JQ_TURNS"'
    def at: (.timestamp? // "") | sub("\\.[0-9]+Z$"; "Z") | (try fromdate catch 0);
    map(select(human or (.type == "assistant" and (said != "")))) as $all
    | ($all | map(.type) | indices("user")) as $turns
    | if ($turns | length) < 2 then empty else $all[$turns[1]:] end
    | map(select(at > $since) | {type, text: said})
    | reduce .[] as $e ([];
        if $e.type == "user" then . + [{human: $e.text, answer: ""}]
        elif length == 0 then [{human: "", answer: $e.text}]
        else .[-1].answer = $e.text end)
    | .[-40:][]
    | (if .human != "" then "## The human\n\n\(.human)\n" else empty end),
      (if .answer != "" then "## The pass answered\n\n\(.answer)\n" else empty end)' "$tp" 2>/dev/null
}

# score_pass <id> <start> <due count> [why] -> "<verdict>\t<detail>" for the finished pass, by the
# shared verdict over log.md (every move is logged) and its assistant turns (a plan is STALLED).
# A pass given nothing has no move to log: NOOP. A why is a pass that never finished. It is
# recorded in passes.tsv and the pass's files go.
score_pass() {
  local id="$1" start="$2" n="$3" why="${4:-}" verdict detail log tp
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  proof_restore "$LEDGER/.proof-$id" || proof_watch "$LEDGER/log.md"
  log="$(mktemp)"
  tp="$(pass_transcript "$id")"
  # The log is the pass's tool calls, each written tool:<name>, then its last text block alone: a
  # report quoting another session ("would you like me to proceed?") is not the pass asking.
  [ -z "$tp" ] || jq -Rrn '[inputs | fromjson? | select(.type == "assistant") | .message.content[]?] as $c
    | ($c[] | select(.name) | "tool:\(.name)"), ([$c[] | .text // empty] | last // empty)' "$tp" > "$log" 2>/dev/null
  if [ -n "$why" ]; then verdict=STALLED
  elif [ "$n" = 0 ]; then verdict=NOOP
  # The plan check is the plan-mode tool call and the pass ending on asking leave, never the
  # shared approval phrases: a pass reports sessions whose plans wait on the human, and "plan
  # awaiting your approval" in its report scored passes 2916535a and 5416cf0e STALLED with every
  # move logged (ar-646). A pass that only planned logs no move, so it is STALLED all the same.
  else verdict="$(AGENT_PROOF_STALL_RE='^tool:ExitPlanMode$|would you like me to proceed' proof_verdict "$log" 0)"
  fi
  rm -f "$log"
  detail="pass ${id:0:8}: $n due, $(( ($(date +%s) - start) / 60 ))m${why:+, $why}"
  printf '%s\t%s\t%s\t%s\t%s\n' "$(date -u -d "@$start" '+%F %H:%M')" "$id" "$verdict" "$detail" "$(lane_cols "$id" "$start" "$tp")" >> "$PASSES"
  pass_cost "$id" "$start" "$tp"
  rm -f "$LEDGER/.proof-$id" "$LEDGER/.handover-$id" "$LEDGER/labels/$id"
  printf '%s\t%s\n' "$verdict" "$detail"
}

# pass_cost <id> <start> [transcript]: the pass's spend as one calls.jsonl line under the runner's
# name, measured by `agent-usage session`. A pass is an interactive session, so agentctl-run never
# recorded it, and until 2026-11-19 the conf's BUDGET_DAY_USD and `agentctl budget` saw $0 of
# about $40 a day. A pass with no measured cost writes no line and says so on stderr, so a dead
# telemetry feed reads as a gap in the journal, never as a quiet day under the cap. The line is under
# $NAME even for a hand run, which budget_check does not hold: the spend is real either way.
pass_cost() {
  local usage end src
  usage="$(timeout "$FLEET_SHEPHERD_USAGE_WAIT" agent-usage session "$1" --json 2>/dev/null)" || usage=""
  if ! jq -e '(.cost_usd // 0) > 0' >/dev/null 2>&1 <<<"$usage"; then
    src="$(jq -r '.usage_source // "none"' 2>/dev/null <<<"$usage")"
    echo "$NAME: pass ${1:0:8} has no measured cost (agent-usage source: ${src:-failed}); calls.jsonl and the day cap miss it" >&2
    return 0
  fi
  end="$(stat -c %Y "${3:-/nonexistent}" 2>/dev/null || date +%s)"
  # shellcheck source=../src/agent-run/lib/calls.sh
  ( . "$AGENT_RUN_LIB/calls.sh" && calls_session "$NAME" "$2" "$(( (end - $2) * 1000 ))" "$usage" ) 2>/dev/null || true
}

# lane_cols <id> <start> [transcript] -> "<model>\t<nudges>\t<survived>\t<missed>\t<wrong>\t<parks>\t<missed kinds>", the
# pass's canary score for passes.tsv, from the lines the machine computed and never from the pass's
# own words, so both models are scored alike. It reads .lane-<id> (its model, then the keys it was
# started with, from hand_due) and SCORE_DUE (this run's check, which cmd_run sets). The keys are a
# snapshot: .handed loses a line once it is not due, which is what a moved nudge does. nudges: the session nudge lines it was handed
# that are gone now; survived: those whose session is due an escalation now (the fact outlived the
# nudge, no progress); missed: the lines it left unhandled; wrong parks: the parks it made (park
# files written while it ran) that this check's pace line calls parked on a clear machine.
lane_cols() {
  local id="$1" start="$2" model end k t nudges=0 survived=0 missed parks=0 wrong=0 now_keys p clear kinds
  model="$(head -n 1 "$LEDGER/.lane-$id" 2>/dev/null)"
  now_keys="$(while IFS= read -r k; do [ -z "$k" ] || due_key "$k"; done <<<"${SCORE_DUE:-}")"
  while IFS= read -r k; do
    [[ "$k" =~ ^nudge\ STALLED:\ ([^ ]+) ]] || continue
    grep -qxF -- "$k" <<<"$now_keys" && continue
    nudges=$((nudges + 1)); t="${BASH_REMATCH[1]}"
    awk -v t="$t" '$1 == "escalate" && $3 == t { f = 1 } END { exit !f }' <<<"$now_keys" &&
      survived=$((survived + 1))
  done < <(tail -n +2 "$LEDGER/.lane-$id" 2>/dev/null)
  rm -f "$LEDGER/.lane-$id"
  missed="$(grep -c '^unhandled: ' <<<"${SCORE_DUE:-}")"
  end="$(stat -c %Y "${3:-/nonexistent}" 2>/dev/null || date +%s)"
  # the targets (<server>/<session>:<window>) the pace line calls parked on a clear machine, and
  # each one's session alone, since a park file is named <session> or <session>:%<pane>, and a window
  # ledger by the window its target recorded
  clear="$(sed -nE 's/^(unhandled: )?pace: parked (.*) while the machine reads CLEAR.*/\2/p' <<<"${SCORE_DUE:-}" |
    tr ',' '\n' | sed -E 's/^ *[^/]*\///; s/ *\[%[0-9]+\]//; s/ *$//' | awk 'NF { print; s = $0; sub(/:.*/, "", s); print s }')"
  for p in "${CLAUDE_ACCT_PARKED_DIR:-$HOME/.agent/parked}"/*; do
    [ -f "$p" ] || continue
    t="$(stat -c %Y "$p")"; [ "$t" -ge "$start" ] && [ "$t" -le "$end" ] || continue
    parks=$((parks + 1))
    [ -z "$clear" ] || ! { grep -qxF -- "${p##*/}" <<<"$clear" ||
      grep -qxF -- "$(sed -n '/^target=[^/]*\//{s///p;q;}' "$p")" <<<"$clear"; } || wrong=$((wrong + 1))
  done
  # the kind of each missed line (watch, overdue, escalate NEEDS, ...), comma-joined, so a week of
  # passes splits missed lines by kind and hour, not only by count
  # One kind per missed line: the due_key prefix, else the line's first word.
  kinds="$(sed -nE 's/^unhandled: (((nudge|escalate) )?[A-Za-z]+( red)?):.*/\1/p; t; s/^unhandled: ([^ :]+).*/\1/p' <<<"${SCORE_DUE:-}" | paste -sd, -)"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s' "${model:--}" "$nudges" "$survived" "${missed:-0}" "$wrong" "$parks" "${kinds:--}"
}

# pass_skill -> the skill a pass runs: the one this runner's conf names, so a rename is one edit there.
pass_skill() {
  local skill
  skill="$(agentctl skill "$NAME" 2>/dev/null)" && [ -n "$skill" ] && { printf '%s\n' "$skill"; return 0; }
  echo "fleet-shepherd: no SKILL= in the $NAME conf (agentctl skill $NAME)" >&2
  return 1
}

# pass_prompt <skill> <due> [handover file]
pass_prompt() {
  local routes roles
  routes="$(routes_for "$2")"
  roles="$(roles_for "$routes")"
  printf '/%s pass\n\nRoles due: %s\n' "$1" "$roles"
  [ "$roles" = none ] || printf 'Read, per role:\n%s\n' "$(route_block "$routes")"
  printf '\nDue this pass (from fleet-shepherd due):\n%s\n' "${2:-nothing}"
  [ -z "${3:-}" ] || printf '\nHandover: %s\n' "$3"
}

# pass_account -> the config dir a pass starts on, empty for the main account: the one claude-acct
# room names. With none it is the best there is, so the pass still runs, and the human hears once,
# at normal: the pass carries on as before. The page is room's own line, which names that account
# and how far past its pace it is; "no account has room" alone read as every account being full.
# room's stdout (the dir) goes out as ours through fd 3, so one call gives both.
pass_account() {
  local why
  if { why="$(claude-acct room 2>&1 >&3 3>&-)"; } 3>&1; then
    rm -f "$NOROOM"
    return 0
  fi
  if [ ! -e "$NOROOM" ]; then
    : > "$NOROOM"
    why="$(tail -n 1 <<<"$why")"; why="${why#claude-acct: }"
    agent-notify -p normal -t "No account has room for new starts" \
      "Passes keep running on the closest account and dispatch starts nothing new.${why:+ ${why^}.}" >/dev/null 2>&1 || true
  fi
  claude-acct pick 2>/dev/null || true
}

# pass_panes -> "<pane>\t<session>\t<window name>\t<1 when a pass, 0 when only marked>" for every
# pane on $SERVER a pass was launched in. launch_pass marks each with the pane option
# @shepherd_pass, which respawn-pane keeps: a pane id reused after a server restart, or a window
# that only carries the name, does not have it. A marked pane is still a pass while its start
# command is the launcher; one respawned into something else is not. Only the launcher's name is
# matched, because tmux re-quotes the command and a ledger path with a space never matched whole.
pass_panes() {
  tmux -L "$SERVER" list-panes -a -F "#{pane_id}"$'\t'"#{session_name}"$'\t'"#{window_name}"$'\t'"#{@shepherd_pass}"$'\t'"#{pane_start_command}" 2>/dev/null |
    awk -F'\t' '$4 != "" { print $1 "\t" $2 "\t" $3 "\t" (index($5, "/.pass.sh") ? 1 : 0) }'
}

# one_pass <pane>: the pane the new pass runs in is the only shepherd on $SERVER. Every other pass
# pane closes (one the runner lost track of, wherever it is); a marked pane now running something
# else loses the mark and keeps running. Another window named $WINDOW in $SESSION, holding no pass,
# takes its command's name, so neither the panel nor the human reads a second shepherd. On
# 2026-11-05 two read as shepherd at once.
one_pass() {
  local p is keep wid name
  while IFS=$'\t' read -r p _ _ is; do
    [ -n "$p" ] && [ "$p" != "$1" ] || continue
    if [ "$is" = 1 ]; then tmux -L "$SERVER" kill-pane -t "$p" 2>/dev/null || true
    else tmux -L "$SERVER" set-option -p -u -t "$p" @shepherd_pass 2>/dev/null || true; fi
  done < <(pass_panes)
  keep="$(tmux -L "$SERVER" display-message -p -t "$1" '#{window_id}' 2>/dev/null)"
  while IFS=$'\t' read -r wid name; do
    [ "$name" = "$WINDOW" ] && [ "$wid" != "$keep" ] || continue
    name="$(tmux -L "$SERVER" display-message -p -t "$wid" '#{pane_current_command}' 2>/dev/null)"
    [ -n "$name" ] && [ "$name" != "$WINDOW" ] || name="$WINDOW-stray"
    tmux -L "$SERVER" rename-window -t "$wid" "$name" 2>/dev/null || true
  done < <(tmux -L "$SERVER" list-windows -t "=$SESSION" -F "#{window_id}"$'\t'"#{window_name}" 2>/dev/null)
}

# pass_model -> the model this pass runs on: the conf's CANARY_MODEL on every CANARY_EVERY-th pass
# (counted by passes.tsv), its MODEL otherwise. The canary lane is scored by lane_cols and compared
# by `fleet-bench canary shepherd`; the conf's MODEL changes only after a week of equal scores.
pass_model() {
  local every="${CANARY_EVERY:-0}"
  if [ -n "${CANARY_MODEL:-}" ] && [[ "$every" =~ ^[1-9][0-9]*$ ]] && [ $(( ($(lines "$PASSES") + 1) % every )) -eq 0 ]; then
    printf '%s' "$CANARY_MODEL"
  else
    printf '%s' "${MODEL:-}"
  fi
}

# lean_flags -> the claude flags that start a pass with only what its roles use (agentctl-run passes
# them through): --tools from the conf's PASS_TOOLS, and every deployed skill and command the routing
# table names no row for listed by name only, so the human talking to a pass can still call one.
# Measured 2026-11-07: a pass listed 112 skills in 21,404 chars and used four, all in the table.
lean_flags() {
  local keep f
  if [ -n "${PASS_TOOLS:-}" ]; then
    if [[ "$PASS_TOOLS" =~ ^[A-Za-z0-9_]+(,[A-Za-z0-9_]+)*$ ]]; then printf ' --tools %q' "$PASS_TOOLS"
    else echo "$NAME: PASS_TOOLS is not a comma list of tool names: $PASS_TOOLS; the pass gets every tool" >&2; fi
  fi
  keep="$(awk -F'\t' '!/^#/ && NF >= 2 { print $2 }' "$FUNCTIONS")"
  f="$({ for f in "$HOME/.claude/skills"/*/SKILL.md; do [ ! -e "$f" ] || { f="${f%/SKILL.md}"; echo "${f##*/}"; }; done
        [ ! -d "$HOME/.claude/commands" ] || (cd "$HOME/.claude/commands" && find -L . -name '*.md' | sed 's|^\./||; s|\.md$||; s|/|:|g')
      } | grep -vxF -f <(printf '%s\n' "$keep") |
      jq -Rnc '[inputs | select(length > 0) | {(.): "name-only"}] | add // {} | if . == {} then empty else {skillOverrides: .} end')"
  [ -z "$f" ] || printf ' --settings %q' "$f"
}

# launch_pass <id> <due> [handover file] [pane]: write the pane's launcher and start it in <pane>,
# the last pass's, with respawn-pane -k, so the new pass takes its place in the same window. With
# no pane, a pass pane already in the pass window (pass_panes) is taken the same way, and only
# with neither does the pass session get a new window. one_pass then closes any other. The
# launcher carries the runner's environment, since a tmux pane gets the server's, not the caller's.
# That includes the conf's caps: agentctl-run checks them again in the pane, and without them it
# holds the pass to lib/budget.sh's defaults, not the caps the shepherd's own check read. It also
# includes the runner's ssh agent, when its socket is live: a worker takes only an agent key over
# BatchMode ssh, and a hub pane holds whatever the last client to attach brought (an ssh attach with
# no forwarding unset it, so 2026-11-27's passes skipped every razer-laptop nudge as unreachable, ar-5878).
launch_pass() {
  local id="$1" n acct v cmd pane skill model ready
  skill="$(pass_skill)" || return 1
  n="$(printf '%s\n' "$2" | grep -c .)"
  acct="$(pass_account)"
  model="$(pass_model)"
  {
    echo '#!/usr/bin/env bash'
    echo "# fleet-shepherd pass $id, $(date -u '+%F %H:%M UTC'). The tmux pane runs this."
    for v in PATH AGENTCTL_NAME AGENTCTL_INBOX AGENTCTL_STATE AGENTCTL_STATE_DIR CLAUDE_TELEMETRY_SERVICE \
             HARNESS ROUTE DATA_CLASS FLEET_SHEPHERD_DIR FLEET_STATE_FILE FLEET_SHEPHERD_LEASE_MIN \
             BUDGET_CALL_USD BUDGET_DAY_USD MAX_CALLS_HOUR; do
      [ -z "${!v:-}" ] || printf 'export %s=%q\n' "$v" "${!v}"
    done
    # A dead socket (a hand run from a forwarded ssh shell since closed) would replace the pane's own.
    [ ! -S "${SSH_AUTH_SOCK:-}" ] || printf 'export SSH_AUTH_SOCK=%q\n' "$SSH_AUTH_SOCK"
    echo 'export FLEET_SHEPHERD_HOLDER=runner'
    # MODEL is this pass's lane (pass_model), not always the conf's
    [ -z "$model" ] || printf 'export MODEL=%q\n' "$model"
    # agentctl-run spends from AGENTCTL_ACCOUNT ("default" is main) and ignores CLAUDE_CONFIG_DIR.
    printf 'export AGENTCTL_ACCOUNT=%q\n' "${acct:-default}"
    # shellcheck disable=SC2016
    echo '. "$HOME/.config/shared-hooks/claude-telemetry.sh" 2>/dev/null || true'
    printf 'exec agentctl-run --role observe --session-id %q%s %q\n' "$id" "$(lean_flags)" "$(pass_prompt "$skill" "$2" "${3:-}")"
  } > "$LEDGER/.pass.sh" || return 1
  printf '%s\n' "${model:--}" > "$LEDGER/.lane-$id"
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null && proof_watch "$LEDGER/log.md" && proof_mark "$LEDGER/.proof-$id"
  cmd="bash $(printf '%q' "$LEDGER/.pass.sh")"
  if ! tmux -L "$SERVER" has-session -t "=$SESSION" 2>/dev/null; then
    # The session is made from its world's manifest, as tmx makes every world. With no server,
    # one started from the runner's unit would die with the unit, so it gets a scope. A server keeps
    # its starter's environment and hands it to every session it makes: started from this runner's,
    # every hub session read as the shepherd (AGENTCTL_NAME, PASS_TOOLS; 2026-11-20). So it starts
    # with the user manager's environment, as one started at login does; a value systemd prints
    # escaped ($'...') is left out rather than passed as a literal.
    if tmux -L "$SERVER" list-sessions >/dev/null 2>&1 || ! command -v systemd-run >/dev/null 2>&1; then
      tmx ensure "$SERVER" "$SESSION" >/dev/null 2>&1
    else
      local -a uenv
      mapfile -t uenv < <(systemctl --user show-environment 2>/dev/null | grep -v "^[A-Za-z_0-9]*=\\$'")
      # No user manager to read (boot catch-up without a bus): say so rather than start a server with
      # no HOME or PATH, or fall back to the runner's environment and leak it again.
      printf '%s\n' "${uenv[@]}" | grep -q '^PATH=' \
        || { echo "$NAME: no user manager environment (systemctl --user show-environment); the $SERVER server is not started" >&2; return 1; }
      systemd-run --user --scope --quiet env -i "${uenv[@]}" "$(command -v tmx)" ensure "$SERVER" "$SESSION" >/dev/null 2>&1
    fi
  fi
  pane="${4:-}"
  [ -n "$pane" ] || pane="$(pass_panes | awk -F'\t' -v s="$SESSION" -v w="$WINDOW" '$2 == s && $3 == w && $4 == 1 { print $1; exit }')"
  if [ -n "$pane" ]; then
    tmux -L "$SERVER" respawn-pane -k -t "$pane" -c "$PASS_CWD" "$cmd" || pane=""
  else
    pane="$(tmux -L "$SERVER" new-window -d -P -F '#{pane_id}' -t "=$SESSION:" -n "$WINDOW" -c "$PASS_CWD" "$cmd")" || pane=""
  fi
  [ -n "$pane" ] || { rm -f "$LEDGER/.proof-$id"; return 1; }
  tmux -L "$SERVER" set-option -p -t "$pane" @shepherd_pass 1 2>/dev/null ||
    echo "$NAME: could not mark pane $pane as the pass, so a run that loses .pass cannot find it: $ATTACH" >&2
  printf '%s\t%s\t%s\t%s\n' "$id" "$(date +%s)" "$n" "$pane" > "$PASS"
  # The pass is the shepherd: no pass moves it, and fleet-sessions counts it apart from the agent
  # sessions. fleet-sessions label needs a live session, and this one is still starting, so the
  # labels are written as fleet-sessions keeps them.
  mkdir -p "$LEDGER/labels" && printf 'manual\nshepherd\n' > "$LEDGER/labels/$id"
  # The lease moves to the new pass now, before it runs: from here the last pass is refused.
  write_lease runner "$id"
  one_pass "$pane"
  tag_pane $(( $(date +%s) + FLEET_SHEPHERD_LEASE_MIN * 60 )) "$pane"
  ready=$(launch_ready "${DISPATCH_HARNESSES:-$HOME/.config/agentctl/harnesses.json}" claude bypassPermissions) ||
    { echo "$NAME: the pass pane is not waited on, claude's ready is unknown: $ready" >&2; return 0; }
  [ -z "$ready" ] || claude-acct trust "$SERVER" "$pane" "$ready" >/dev/null 2>&1 ||
    echo "$NAME: claude did not show \"$ready\"; look at the pane: $ATTACH" >&2
}

# sweeping -> "<id>\t<status>\t<minutes>" for the lease holder or the last pass when it is mid-sweep:
# working, nobody talking to it, under PASS_MAX_MIN. A second pass then would act on the same due
# lines. The last pass's age runs from its start, a holder's from its lease.
sweeping() {
  local hid at id start st age now
  now="$(date +%s)"
  { read -r _ at hid _; } 2>/dev/null < "$LEASE" || true
  { read -r id start _; } 2>/dev/null < "$PASS" || true
  [ "${hid:--}" != - ] && [ "$hid" != "${id:-}" ] || hid=""
  for id in ${id:+"$id"} ${hid:+"$hid"}; do
    [ "$id" = "$hid" ] && start="$at"
    st="$(pass_status "$id")"
    [ "$st" != idle ] && [ "$st" != gone ] || continue
    age=$(( (now - ${start:-0}) / 60 ))
    [ "$age" -lt "$FLEET_SHEPHERD_PASS_MAX_MIN" ] || continue
    ! talking "$id" || continue
    printf '%s\t%s\t%s\n' "$id" "$st" "$age"
    return 0
  done
  return 1
}

# with_human -> "<id>\t<status>\t<minutes>" when the human is talking to the pass running now
# and replacing it would cut them off: it is answering, or it is under PASS_MAX_MIN old. An idle
# pass past that is replaced like any other, and what they said goes to the next pass, so a long
# talk does not stop the sweeps (70 minutes with none on 2026-11-04).
with_human() {
  local id start st age
  { read -r id start _; } 2>/dev/null < "$PASS" || return 1
  [ -n "${id:-}" ] && talking "$id" || return 1
  st="$(pass_status "$id")"
  [ "$st" != gone ] || return 1
  age=$(( ($(date +%s) - ${start:-0}) / 60 ))
  [ "$st" != idle ] || [ "$age" -lt "$FLEET_SHEPHERD_PASS_MAX_MIN" ] || return 1
  printf '%s\t%s\t%s\n' "$id" "$st" "$age"
}

# replace_pass <id> <start> <due count> <pane>: score the pass the run replaces (STALLED when it is
# still working: sweeping and with_human already let a young one be) and settle its pane. In the
# pass session, alive or dead, the pane is reused: reuse is set to it. Elsewhere (a pass resumed
# into another session) it closes. A gone pass whose pane runs something else is left alone,
# since that is no longer the pass. Sets reuse, sd, and sv to a verdict that fails the run.
replace_pass() {
  local id="$1" st place p sess dead why="" scored
  st="$(pass_status "$id")"
  [ "$st" = idle ] || [ "$st" = gone ] || why="still $st, replaced"
  if place="$(pass_place "$id" "$4")"; then
    IFS=$'\t' read -r p sess _ _ dead <<<"$place"
    if [ "$st" != gone ] || [ "$dead" = 1 ]; then
      if [ "$sess" = "$SESSION" ]; then reuse="$p"; else tmux -L "$SERVER" kill-pane -t "$p" 2>/dev/null; fi
    fi
  fi
  scored="$(score_pass "$id" "$2" "$3" "$why")"
  [ -n "$scored" ] || return 0
  echo "$NAME: ${scored%%$'\t'*} ${scored#*$'\t'}"
  case "$scored" in FAILED*|STALLED*) sv="${scored%%$'\t'*}" ;; esac
  sd+="${sd:+; }${scored#*$'\t'}"
}

# stuck_min -> minutes with lines due and no pass before the shepherd reads as stuck.
stuck_min() {
  if cut -f4 "$DUE_LAST" 2>/dev/null | grep -E -- "$FLEET_SHEPHERD_URGENT_RE" >/dev/null; then echo "$FLEET_SHEPHERD_STUCK_MIN"
  else echo $(( FLEET_SHEPHERD_STUCK_MIN + FLEET_SHEPHERD_DEBOUNCE_MIN )); fi
}

# no_pass_why <due> -> why this run starts no pass; exit 1 when it should start one. Nothing due
# starts none; something due starts one once FLEET_SHEPHERD_DEBOUNCE_MIN (less the tick slack) has
# passed since the last pass started, or at once for a line FLEET_SHEPHERD_URGENT_RE matches.
no_pass_why() {
  local start="" age slack
  [ -n "$1" ] || { echo "nothing due"; return 0; }
  grep -qE -- "$FLEET_SHEPHERD_URGENT_RE" <<<"$1" && return 1
  { read -r _ start _; } 2>/dev/null < "$PASS" || true
  [ -n "$start" ] || return 1
  age=$(( ($(date +%s) - start) / 60 ))
  # the slack never exceeds half the debounce, so a short DEBOUNCE_MIN is not disabled by it
  slack=$(( FLEET_SHEPHERD_TICK_SLACK_MIN < FLEET_SHEPHERD_DEBOUNCE_MIN / 2 ? FLEET_SHEPHERD_TICK_SLACK_MIN : FLEET_SHEPHERD_DEBOUNCE_MIN / 2 ))
  [ $(( age + slack )) -lt "$FLEET_SHEPHERD_DEBOUNCE_MIN" ] || return 1
  echo "$(grep -c . <<<"$1") due, none urgent, last pass ${age}m ago"
}

# hand_keys <keys>: record due keys as handed now; a key already handed keeps its first time.
# The one writer of .handed rows (receipts prunes them).
hand_keys() {
  touch "$HANDED"
  { cat "$HANDED"; awk -v t="$(date +%s)" 'NF { print $0 "\t" t }' <<<"$1"; } | awk -F'\t' '!s[$1]++' > "$HANDED.tmp" \
    && mv -f "$HANDED.tmp" "$HANDED"
}

# hand_due <id> <due>: the lines pass <id> was started with are handed to it, so the next check can
# hold the ones it leaves against it, and its lane file keeps them for its score (lane_cols).
hand_due() {
  local l keys
  keys="$(while IFS= read -r l; do [ -z "$l" ] || due_key "$l"; done <<<"$2")"
  hand_keys "$keys"
  [ ! -e "$LEDGER/.lane-$1" ] || printf '%s\n' "$keys" >> "$LEDGER/.lane-$1"
}

# run_locked <run|check>: cmd_run or cmd_check_routed, one at a time. Two runs (the timer and a hand
# run) would each read the same .pass and start a pass, and a check beside a run (a fleet-lead
# pass's check while the runner samples) rewrites the samples' ledgers (.budget,
# $SHARED_ITEMS, the close claims) under it and can park or page twice. flock -o holds the lock in
# flock itself, so nothing the run starts (a tmux server, a page sent in the background) inherits
# it and holds it past the run. A run that loses starts nothing; a check waits CHECK_WAIT for it,
# since its caller wants the due lines, then exits 75. A run that hangs holding it shows as `stuck`
# (no pass started in STUCK_MIN).
run_locked() {
  require_table
  local fn=cmd_run wait=(-n) rc=0
  [ "$1" = run ] || { fn=cmd_check_routed; wait=(-w "$FLEET_SHEPHERD_CHECK_WAIT"); }
  if [ -n "$RUN_LOCKED" ]; then "$fn"; return; fi
  [ "$fn" = cmd_check_routed ] || [ -n "$SERVER" ] || die "no world declares session $SESSION"
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  FLEET_SHEPHERD_RUN_LOCKED=1 flock "${wait[@]}" -o -E 75 "$LEDGER/.run.lock" "$0" "$1" || rc=$?
  [ "$rc" = 75 ] || return "$rc"
  if [ "$fn" = cmd_check_routed ]; then
    echo "$NAME: a run held the run lock past ${FLEET_SHEPHERD_CHECK_WAIT}s: no check; run it again once that run ends" >&2
    return 75
  fi
  echo "$NAME: a run or a check holds the run lock now: no second pass"
  publish WORKED "a run or a check held the run lock: no second pass"
}

# close_early: a run that starts no pass because one is mid-sweep or with the human still closes
# what is closable. cmd_check is where close_sample normally runs, and these returns come before
# it, so a pass busy for the whole cadence (a pass takes about as long as a run interval) left a
# DONE, LANDED or stalled-with-nothing-to-land row untyped until a run found the pass idle. The
# document is refreshed first, as cmd_check does, so the verdicts are this run's.
close_early() {
  fleet-sessions --write >/dev/null || { echo "$NAME: fleet-sessions --write failed: no close this run" >&2; return 0; }
  cmd_holds 2>/dev/null && pr_park_sample
  cmd_holds 2>/dev/null && close_sample
  cmd_holds 2>/dev/null && takeover_sample
  return 0
}

cmd_run() {
  [ -n "$SERVER" ] || die "no world declares session $SESSION"
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  local id start n pane st busy sv="" sd=""
  # Ghost runs first: deterministic, and owed every run whether or not a pass starts.
  cmd_ghost_runs
  # Never two passes at once: the holder mid-sweep finishes, and the next run looks again.
  if busy="$(sweeping)"; then
    IFS=$'\t' read -r id st n <<<"$busy"
    echo "$NAME: pass ${id:0:8} is mid-sweep ($st, ${n}m) and nobody is talking to it: no new pass"
    close_early
    publish WORKED "pass ${id:0:8} mid-sweep, ${n}m: no new pass"
    return 0
  fi
  if busy="$(with_human)"; then
    IFS=$'\t' read -r id st n <<<"$busy"
    echo "$NAME: the human is talking to pass ${id:0:8} ($st, ${n}m): no new pass"
    close_early
    publish WORKED "pass ${id:0:8} talking to the human, ${n}m: no new pass"
    return 0
  fi
  # A document it could not refresh is the pass's first problem, not a reason to have no pass.
  local due due_rc=0 trouble="" hold
  due="$(FLEET_SHEPHERD_HAND=0 cmd_check)" || due_rc=$?
  SCORE_DUE="$due"
  if [ "$due_rc" -gt 1 ]; then
    trouble="could not refresh or read the state document"
    due="$trouble: fleet-sessions --write, $STATE_FILE"
  fi
  [ -z "$due" ] || printf '%s: due\n%s\n' "$NAME" "$due"
  if [ -z "$trouble" ] && hold="$(no_pass_why "$due")"; then
    echo "$NAME: $hold: no new pass"
    publish WORKED "$hold: no new pass"
    return 0
  fi
  # The conf's day and hour caps (BUDGET_DAY_USD, MAX_CALLS_HOUR) over the passes' cost lines
  # (pass_cost), as agentctl-run checks a print call: over either, no new pass, and budget_stop
  # reports BLOCKED and pages the raise once a day. A hand run (no AGENTCTL_NAME) is not checked,
  # per the repo CLAUDE.md hard limit. The running pass is costed when it is replaced below, so the
  # check lags one pass (under $1): a checkpoint, as the caps are.
  # A subshell, since budget_stop exits 75 (EX_BUDGET), which run_locked reads as a held run lock;
  # any other failure is the check's own fault, said, and the pass still starts.
  local over brc=0
  # shellcheck source=../src/agent-run/lib/budget.sh
  over="$( . "$AGENT_RUN_LIB/budget.sh" && budget_check 2>&1 )" || brc=$?
  if [ "$brc" = 75 ]; then echo "$NAME: no new pass: ${over#agentctl-run: }"; return 0; fi
  [ "$brc" = 0 ] || echo "$NAME: budget check failed (exit $brc): ${over:-no output}; starting the pass anyway" >&2
  local new hand turns reuse="" skill
  # Before the last pass is replaced: a conf naming no skill must not cost the pass that is running.
  skill="$(pass_skill)" || { publish FAILED "no SKILL= in the $NAME conf"; return 1; }
  new="$(cat /proc/sys/kernel/random/uuid)" || return 1
  hand="$LEDGER/.handover-$new"
  # The last pass is replaced in its own pane, and what the human said to it goes to the new one.
  if { read -r id start n pane; } 2>/dev/null < "$PASS" && [ -n "$id" ]; then
    turns="$(conversation "$id" "$start")"
    [ -z "$turns" ] || printf '# Pass %s\n\n%s\n\n' "${id:0:8}" "$turns" > "$hand"
    replace_pass "$id" "$start" "$n" "$pane"
    rm -f "$PASS"
  fi
  if ! launch_pass "$new" "$due" "$([ ! -s "$hand" ] || echo "$hand")" "$reuse"; then
    rm -f "$hand"
    publish FAILED "${sd:+$sd; }could not start a pass in tmux -L $SERVER session $SESSION"
    return 1
  fi
  hand_due "$new" "$due"
  echo "$NAME: started pass ${new:0:8}: $ATTACH"
  local detail
  detail="${sd:+$sd; }started pass ${new:0:8}: $(printf '%s\n' "$due" | grep -c .) due, $ATTACH"
  if [ -n "$trouble" ]; then publish FAILED "$trouble; $detail"; return "$due_rc"; fi
  publish "${sv:-WORKED}" "$detail"
  [ -z "$sv" ]
}

# open: the pane of the pass running now, wherever it is; with none, the pass window, else the
# pass session. It never starts or resumes a session: a key that did made a second shepherd on
# 2026-11-05.
cmd_open() {
  local id="" pane="" place t
  { read -r id _ _ pane; } 2>/dev/null < "$PASS" || true
  if [ -n "$id" ] && place="$(pass_place "$id" "$pane")"; then
    t="$(cut -f2,3 --output-delimiter=: <<<"$place")"
  else
    tmux -L "$SERVER" has-session -t "=$SESSION" 2>/dev/null || die "no pass running (fleet-shepherd passes)"
    t="$SESSION:"
    ! tmux -L "$SERVER" list-windows -t "=$SESSION" -F '#{window_name}' 2>/dev/null | grep -qxF "$WINDOW" ||
      t="$SESSION:$WINDOW"
  fi
  if [ -n "${TMUX:-}" ] && command -v agent-panel >/dev/null 2>&1; then
    agent-panel jump "$SERVER/$t"
  else
    exec tmux -L "$SERVER" attach -t "=$t"
  fi
}

# passes [n]: the pass running now, then the last n scored, newest first.
cmd_passes() {
  local id start n
  if { read -r id start n _; } 2>/dev/null < "$PASS" && [ -n "$id" ]; then
    printf '%s\t%s\tnow\t%s due, %s\n' "$(date -u -d "@$start" '+%F %H:%M')" "$id" "$n" "$(pass_status "$id")"
  elif [ ! -s "$PASSES" ]; then
    echo "no passes yet: the runner starts one when something is due (agentctl status shepherd)"
    return 0
  fi
  tail -n "${1:-20}" "$PASSES" 2>/dev/null | tac
  return 0
}

lines() { local c; c="$(grep -c . "$1" 2>/dev/null)"; echo "${c:-0}"; }

# stats: the numbers, read from the ledgers as they are; writes nothing. A 24h count reads log.md's
# `- HH:MM UTC MM-DD: <verb> ...` receipts, so a pass that moved a line without logging it is not counted.
cmd_stats() {
  local now id="" start="" where="" pane="" place last="" lstart lid lverdict st=""
  now=$(date +%s)
  { read -r id start _ pane; } 2>/dev/null < "$PASS" || true
  last="$(tail -n 1 "$PASSES" 2>/dev/null)"
  IFS=$'\t' read -r lstart lid lverdict _ <<<"$last"
  [ -z "$lstart" ] || lstart="$(date -u -d "$lstart" +%s 2>/dev/null)" || lstart=""
  if [ -n "$id" ]; then
    st="$(pass_status "$id")"
    place="$(pass_place "$id" "$pane")" && where="$(cut -f2,3 --output-delimiter=: <<<"$place")"
  fi
  { [ ! -r "$LEDGER/log.md" ] || awk -v now="$(date -u '+%m-%d %H:%M')" -v cut="$(date -u -d '24 hours ago' '+%m-%d %H:%M')" '
    match($0, /^- [0-9][0-9]:[0-9][0-9] UTC [0-9][0-9]-[0-9][0-9]: /) {
      k = substr($0, 13, 5) " " substr($0, 3, 5)
      if (cut <= now ? (k < cut || k > now) : (k < cut && k > now)) next
      v = $5; sub(/:$/, "", v); print v
    }' "$LEDGER/log.md"; } |
    jq -Rsc --argjson now "$now" --argjson pstart "${start:-null}" --argjson lstart "${lstart:-null}" \
      --arg verdict "$lverdict" --arg lid "$lid" --arg id "$id" --arg st "$st" \
      --arg attach "tmux -L $SERVER attach -t ${where:-$SESSION:$WINDOW}" \
      --argjson due "$(lines "$DUE_LAST")" \
      --argjson unhandled "$(cut -f4 "$DUE_LAST" 2>/dev/null | grep -c '^unhandled: ')" \
      --argjson streak "$(cat "$UNHANDLED" 2>/dev/null | awk -F'\t' '$2 + 0 > m { m = $2 + 0 } END { print m + 0 }')" \
      --argjson skipped "$(lines "$SKIPPED")" \
      --argjson paged "$(lines "$PAGED")" \
      --argjson passes "$(awk -F'\t' -v c="$(date -u -d '24 hours ago' '+%F %H:%M')" '$1 >= c' "$PASSES" 2>/dev/null | grep -c .)" \
      --argjson stuckmin "$(stuck_min)" '
      (split("\n") | map(select(length > 0))) as $v
      | def n(w): $v | map(select(. == w)) | length;
      def nul: if . == "" then null else . end;
      ($pstart // $lstart) as $start
      | (if $start == null then null else $now - $start end) as $age
      | (if $due > 0 and ($age == null or $age > $stuckmin * 60)
           then "\($due) due and no pass started in \(if $age == null then "the ledger" else "\($age / 60 | floor)m" end)"
         elif $streak >= 2 then "an unhandled due line at \($streak) checks in a row"
         else null end) as $stuck
      | {state: $due, due: $due, unhandled: $unhandled, unhandled_checks: $streak, skipped: $skipped, paged: $paged,
         nudges_24h: n("nudged"), escalations_24h: n("escalated"), skips_24h: n("skipped"),
         takeovers_24h: n("takeover"), takeovers_failed_24h: n("takeover-failed"),
         passes_24h: $passes, pass_running: ($id != ""),
         pass_id: ($id | nul), pass_status: ($st | nul),
         pass_age_s: (if $pstart == null then null else $now - $pstart end),
         attach: (if $id == "" then null else $attach end),
         last_pass_epoch: $start, last_pass_age_s: $age,
         last_pass_id: ($lid | nul), last_verdict: ($verdict | nul),
         stuck: ($stuck != null), stuck_why: $stuck}'
}

# stuck: exit 1 naming why when the shepherd has stopped passing, else 0 (stats decides; the
# Sentinel watch shepherd-stuck runs it). The output is what the page carries.
cmd_stuck() {
  local s
  s="$(cmd_stats)" && [ -n "$s" ] || die "could not read the shepherd's ledger at $LEDGER"
  if [ "$(jq -r .stuck <<<"$s")" != true ]; then
    jq -r '"passing: \(.due) due, last pass \(if .last_pass_age_s then "\(.last_pass_age_s / 60 | floor)m ago" else "none on record" end)"' <<<"$s"
    return 0
  fi
  jq -r '"stuck: \(.stuck_why)",
    "last pass: \(.last_pass_id // "none" | .[:8]) \(.last_verdict // "")",
    (if .pass_id then "pass now: \(.pass_id[:8]) \(.pass_status), \(.pass_age_s // 0 | . / 60 | floor)m: \(.attach)" else empty end)' <<<"$s"
  head -n 5 "$DUE_LAST" 2>/dev/null | cut -f4
  return 1
}
