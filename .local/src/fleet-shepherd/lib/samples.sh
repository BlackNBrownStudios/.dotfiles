# shellcheck shell=bash
# fleet-shepherd lib/samples.sh: The checks' acting samples: budget, PR park, takeover, close and shared-row samples, the pane helpers, settle, and the say and budget subcommands.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# item_budget <item json>: print its `<size> <usd>`, by the `#size/` tag of its task (row_size_set);
# an xl item has no budget of its own, so it gets the unsized one
item_budget() {
  local SIZE
  row_size_set "$(jq -r '.task // ""' <<<"$1")"
  case "$SIZE" in
    S) echo "s $FLEET_SHEPHERD_BUDGET_S" ;;
    M) echo "m $FLEET_SHEPHERD_BUDGET_M" ;;
    L) echo "l $FLEET_SHEPHERD_BUDGET_L" ;;
    *) echo "unsized $FLEET_SHEPHERD_BUDGET_USD" ;;
  esac
}

# budget_sample: hold each queue session to its item's budget, as checkpoints. Each whole budget
# an item's sessions pass is one checkpoint, handled once: a WORKING session carries on (logged)
# up to FLEET_SHEPHERD_BUDGET_EXTEND budgets; one STALLED at a checkpoint, or still
# WORKING past the last, is parked (`claude-acct park`, resumable) and the human is paged once. A
# park refused because the turn is running is pending and retried every sample until its turn
# ends. A session waiting on the human, or finished, costs nothing more, so it is only logged.
# An unpark buys one more budget before the next checkpoint. No cost read means no checkpoint.
budget_sample() {
  local costs target bucket slug sids item size cap usd n had st why out
  costs="$(claude-acct cost 2>/dev/null)" && [ -n "$costs" ] || return 0
  touch "$BUDGETS" 2>/dev/null || return 0
  while IFS=$'\t' read -r target bucket slug sids; do
    item="$(agent-queue show "$slug" --json 2>/dev/null)" || continue
    read -r size cap < <(item_budget "$item")
    # bounded: a number, flag or timestamp
    read -r usd n < <(jq -r --slurpfile c <(printf '%s\n' "$costs") --arg sids "$sids" --argjson cap "$cap" '
      ([(.sessions // "" | split(" ")[]), ($sids | split(" ")[])] | map(select(. != "")) | unique
       | map($c[0][.] // 0) | add // 0) as $u | "\($u * 100 | round / 100) \($u / $cap | floor)"' <<<"$item")
    read -r had st < <(awk -F'\t' -v k="$slug" '$1 == k { n = $2; s = $3 } END { print n + 0, (s == "" ? "-" : s) }' "$BUDGETS")
    why="$slug spent \$$usd, ${n}x its \$$cap $size budget"
    if [ "$st" != pending ]; then
      [ "$n" -gt "$had" ] || continue
      case "$bucket" in
        WORKING) [ "$n" -ge "$FLEET_SHEPHERD_BUDGET_EXTEND" ] || {
                   budget_mark "$slug" "$n" extended "budget: $target ($why), still working: carries on to $((n + 1))x"; continue; } ;;
        STALLED) ;;
        *) budget_mark "$slug" "$n" left "budget: $target ($why), $bucket: not parked, it is not spending"; continue ;;
      esac
    fi
    if out="$(claude-acct park "$target" --why budget 2>&1)"; then
      budget_mark "$slug" "$n" parked "budget: parked $target ($why, $bucket)"
      [ "$st" = pending ] || budget_page "Session parked at its budget: $target" "$why, $bucket. Resume it with claude-acct unpark $target; it runs one more budget before the next checkpoint."
    elif [[ "$out" == *"busy mid-turn"* || "$out" == *"background shells"* ]]; then
      [ "$st" = pending ] && continue
      budget_mark "$slug" "$n" pending "budget: $target ($why, $bucket) parks once its turn ends"
      budget_page "Session past its budget: $target" "$why, $bucket. It parks once its turn ends; claude-acct unpark $target resumes it."
    else
      budget_mark "$slug" "$n" left "budget: could not park $target ($why): ${out##*: }"
    fi
  done < <(jq -r "$KEPT_JQ"'(.sessions // [])[] | select(.dispatch != null and (kept | not))
    | [.target, .bucket, (.dispatch | sub("^[^:]*: "; "")), (.session_id // "")] | @tsv' "$STATE_FILE" 2>/dev/null)
}

# budget_mark <item> <budgets> <state> <log line>: one checkpoint handled, in the ledger and log.md
budget_mark() {
  { grep -v "^$1"$'\t' "$BUDGETS"; printf '%s\t%s\t%s\n' "$1" "$2" "$3"; } > "$BUDGETS.tmp" && mv "$BUDGETS.tmp" "$BUDGETS"
  cmd_log "$4" >/dev/null
}

budget_page() { agent-notify -p high -t "$1" -r "file:$LEDGER/log.md" "$2" >/dev/null 2>&1 || true; }

pr_park_sample() {
  local sid target slug num repo item ref out st
  touch "$PRPARKS" 2>/dev/null || return 0
  while IFS=$'\t' read -r sid target slug num repo; do
    [ "$num" != - ] || continue
    item="$(agent-queue show "$slug" --json 2>/dev/null)" || continue
    ref="$repo#$num"
    [ "$repo" != - ] || ref="$(jq -r --arg n "$num" '[(.open_pr // ""), (.pr // "" | tostring)] | map(split(" ")[])
      | map(select(test("^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$") and endswith("#" + $n))) | first // empty' <<<"$item")"
    [[ "$ref" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$ ]] || continue
    st="$(awk -F'\t' -v s="$sid" -v r="$ref" '$1 == s && $2 == r { print $3 }' "$PRPARKS")"
    if out="$(claude-acct park "$target" --why pr --for "$slug" --pr "$ref" 2>&1)"; then
      pr_park_mark "$sid" "$ref" - "pr park: parked $target on $ref, waiting on its checks or its landing turn ($slug)"
    elif [[ "$out" == *"busy mid-turn"* || "$out" == *"background shells"* ]]; then
      [ "$st" = pending ] || pr_park_mark "$sid" "$ref" pending "pr park: $target waits on $ref ($slug) and parks once its turn and background shells end"
    else
      [ "$st" = left ] || pr_park_mark "$sid" "$ref" left "pr park: could not park $target on $ref ($slug): ${out##*: }"
    fi
  # bounded: a numeric setting
  done < <(jq -r --argjson idle "$FLEET_IDLE_CLOSE_MIN" "$KEPT_JQ$PR_PARK_JQ" "$STATE_FILE" 2>/dev/null)
}

# pr_park_mark <session id> <pr ref> <state> <log line>: one outcome in the ledger and log.md
pr_park_mark() {
  { awk -F'\t' -v s="$1" -v r="$2" '!($1 == s && $2 == r)' "$PRPARKS"; [ "$3" = - ] || printf '%s\t%s\t%s\n' "$1" "$2" "$3"; } > "$PRPARKS.tmp" && mv "$PRPARKS.tmp" "$PRPARKS"
  cmd_log "$4" >/dev/null
}

# takeover_sample: the takeover step (ar-3741). A STALLED row (TAKEOVER_JQ) whose nudge is FLEET_SHEPHERD_TAKEOVER_MIN
# old and which has been quiet that long has its window closed through wind-down.sh close, the one closer
# close_sample's WINDOW path uses, once its work is safe: a clean tree, commits on a remote, a branch off
# the trunk and a queue item of its own. fleet-dispatch reap then gives the step to a fresh agent
# (own_parked_pr, takeover_branch); the shepherd starts nothing. Only a pane at an empty idle prompt is
# closed, so a draft is left. A row it cannot hand over, a close that fails, or a branch already taken over
# FLEET_SHEPHERD_TAKEOVER_TRIES times pages once per fact: since a STALLED row no longer escalates, that
# page is the only one it gets until the session works again (takeover_unpage). The tries are counted on
# the branch in $TAKEOVERS, since a taker is a new session. A fleet worker's row is read and closed on its machine over the one ssh path (pane_run),
# by its own stowed wind-down.sh as close_sample does; a worker that does not answer (ssh's 255) is
# neither closed nor paged, and the next check tries again.
# A headless run (GATEWAY_RUN_JQ: `opencode run`, stdin /dev/null) is never nudged, since nothing reaches it, so it
# needs no nudge mark: quiet FLEET_SHEPHERD_TAKEOVER_MIN is enough, and it is closed with no idle prompt, having
# none and no draft to lose. Its work is checked like any other's, so a dirty tree pages the human (ar-9347).
# A canary eval's row (its item's `canary` in the state doc: a canary item still running for the session, in a lane
# outside a sandbox, fleet-sessions collect_item) is closed with no branch, tree or push check: it runs on a detached HEAD by design, and its diff is a throwaway the score puts
# aside, not work to save. reap then settles its item by its asks, else failed, as a human closing it after the
# page did. 6 of the 7 "no branch of its own" pages from 11-20 to 12-07 were canaries, 7h of one trip (ar-5878).
# takeover_blocker <branch> <cwd> <dirty> <item> <host|-> [canary slug|-] -> why no fresh agent can take the
# row over, nothing when one can; exit 2, nothing printed, when its worker did not answer over ssh.
takeover_blocker() {
  local branch="$1" cwd="$2" dirty="$3" item="$4" host="$5" n out rc=0
  [ "$item" != - ] || { echo "no queue item owns it, so no agent would take it over"; return; }
  [ "${6:--}" = - ] || return 0
  case "$branch" in -|main|master|HEAD) echo "it holds no branch of its own"; return ;; esac
  [ "$dirty" != x ] || { echo "its tree state could not be read"; return; }
  [ "$dirty" = 0 ] || { echo "its tree has uncommitted changes"; return; }
  pane_run "$host" git -C "$cwd" rev-parse -q --verify HEAD >/dev/null 2>&1 || rc=$?
  [ "$host" = - ] || [ "$rc" != 255 ] || return 2
  [ "$rc" = 0 ] || { echo "its checkout cannot be read"; return; }
  rc=0; out="$(pane_run "$host" git -C "$cwd" branch -r --contains HEAD 2>/dev/null)" || rc=$?
  [ "$host" = - ] || [ "$rc" != 255 ] || return 2
  [ -n "$(grep -m 1 . <<<"$out")" ] || { echo "its commits are not pushed"; return; }
  n="$(awk -F'\t' -v b="$branch" '$1 == "close" && $2 == b { n++ } END { print n + 0 }' "$TAKEOVERS")"
  [ "$n" -lt "$FLEET_SHEPHERD_TAKEOVER_TRIES" ] || echo "branch $branch was taken over $n times and stalled again"
}

# takeover_unpage: drop each page line whose session worked again since its page (ar-8341): the state
# document shows it on another fact, or active after the page (generated_epoch minus idle_min later than the
# line's epoch). Without it a session back on the same STALLED fact was never paged again, and its
# takeover_paged kept freeing its pace slot (ar-8000). A session the document does not show, a blind row,
# a row with no idle_min, and a line with no epoch (written before ar-8341) are kept: no fact read is no move.
takeover_unpage() {
  local keep
  grep -q '^page' "$TAKEOVERS" 2>/dev/null || return 0
  # The fact goes through the same @tsv the loop below reads it from, so a backslash in it matches the line.
  keep="$(jq -r --rawfile ledger "$TAKEOVERS" '
    (.generated_epoch // null) as $gen
    | (reduce (.sessions // [])[] as $r ({};
        if ($r.session_id | type) == "string" and (($r.blind // false) | not) then .[$r.session_id] = $r else . end)) as $rows
    | $ledger | split("\n")[] | select(length > 0) | . as $line | split("\t") as $f
    | if $f[0] != "page" or $rows[$f[1] // ""] == null then $line
      else $rows[$f[1]] as $r
      | if ([($r.fact // "-") | tostring | gsub("[\t\n]"; " ") | if . == "" then "-" else . end] | @tsv) != $f[2] then empty
        elif $gen != null and ($r.idle_min | type) == "number" and (($f[3] // "") | test("^[0-9]+$"))
             and $gen - ($r.idle_min * 60) > ($f[3] | tonumber) then empty
        else $line end
      end' "$STATE_FILE")" || { echo "fleet-shepherd: takeover_unpage could not read $STATE_FILE or $TAKEOVERS: no page line expires this check" >&2; return 0; }
  [ "$keep" != "$(cat "$TAKEOVERS")" ] || return 0
  { { [ -z "$keep" ] || printf '%s\n' "$keep"; } > "$TAKEOVERS.tmp" && mv "$TAKEOVERS.tmp" "$TAKEOVERS"; } ||
    { rm -f "$TAKEOVERS.tmp"; echo "fleet-shepherd: takeover_unpage could not rewrite $TAKEOVERS" >&2; }
}

takeover_sample() {
  local sid target pane fact idle branch cwd dirty item canary headless at when now why rc n srv host wdc past acted=""
  local wd="${FLEET_WIND_DOWN:-$SHEPHERD_BIN/../src/tmux/wind-down.sh}"
  now="$(date +%s)"
  touch "$TAKEOVERS" 2>/dev/null || return 0
  takeover_unpage
  while IFS=$'\t' read -r sid target pane fact idle branch cwd dirty item canary headless; do
    case "$sid" in ''|*/*|.|..) continue ;; esac
    srv="$(pane_server "$target")"; [ -n "$srv" ] && [[ "$pane" == %* ]] || continue
    past="past its nudge"
    if [ "$headless" = true ]; then
      past="as a headless run no nudge reaches"
    else
      at="$(sed -n '/^at: /{s///p;q;}' "$LEDGER/$sid" 2>/dev/null)"
      when="$(date -d "$at" +%s 2>/dev/null)" || continue
      [ $((now - when)) -ge $((FLEET_SHEPHERD_TAKEOVER_MIN * 60)) ] || continue
    fi
    [ "$idle" -ge "$FLEET_SHEPHERD_TAKEOVER_MIN" ] || continue
    awk -F'\t' -v s="$sid" -v f="$fact" '$1 == "page" && $2 == s && $3 == f { found = 1 } END { exit !found }' "$TAKEOVERS" && continue
    host="$(pane_host "$target")"
    [ "$host" = - ] || pane_lib || continue
    rc=0; why="$(takeover_blocker "$branch" "$cwd" "$dirty" "$item" "$host" "$canary")" || rc=$?
    [ "$rc" != 2 ] || continue
    if [ -z "$why" ]; then
      [ "$headless" = true ] || pane_takes_keys "$host" "$srv" "$pane" || continue
      wdc=("$wd"); [ "$host" = - ] || wdc=(sh -c 'exec "$HOME/.local/src/tmux/wind-down.sh" "$@"' wind-down)
      rc=0; pane_run "$host" "${wdc[@]}" close --server "$srv" --pane "$pane" --sid "$sid" >/dev/null 2>&1 || rc=$?
      [ "$host" = - ] || [ "$rc" != 255 ] || continue
      if [ "$rc" = 0 ] && [ "$canary" != - ]; then
        printf 'close\t%s\t%s\t%s\n' "$canary" "$now" "$sid" >> "$TAKEOVERS"
        cmd_log "takeover: $target: closed its window, quiet ${idle}m $past; canary $canary has no work to save, reap settles it" >/dev/null
        acted=$EPOCHSECONDS
        continue
      elif [ "$rc" = 0 ]; then
        n="$(awk -F'\t' -v b="$branch" '$1 == "close" && $2 == b { n++ } END { print n + 0 }' "$TAKEOVERS")"
        printf 'close\t%s\t%s\t%s\n' "$branch" "$now" "$sid" >> "$TAKEOVERS"
        cmd_log "takeover: $target: closed its window, quiet ${idle}m $past; item $item takes branch $branch over (try $((n + 1)) of $FLEET_SHEPHERD_TAKEOVER_TRIES)" >/dev/null
        acted=$EPOCHSECONDS
        continue
      fi
      why="closing its window failed (exit $rc)"
    fi
    # A page agent-notify refused is not recorded, so the next check tries it again.
    agent-notify -p high -k decision -t "$target: stalled and not taken over" -r "tmux:$target" \
      "$target has sat STALLED ${idle}m $past and no fresh agent can take it over: $why. Finish or close it by hand." >/dev/null 2>&1 || continue
    printf 'page\t%s\t%s\t%s\n' "$sid" "$fact" "$EPOCHSECONDS" >> "$TAKEOVERS"
    cmd_log "takeover-failed: $target: paged, $why" >/dev/null
  done < <(jq -r "$FIN_JQ$CLOSE_NUDGE_JQ$CLOSE_REFUSED_JQ$TAKEOVER_JQ"'(.sessions // [])[] | select(takeover_row)
    | select(all(.session_id, .target, .pane; type == "string" and . != "" and (test("[\t\n]") | not)))
    | [.session_id, .target, .pane, ((.fact // "-") | tostring | gsub("[\t\n]"; " ")), ((.idle_min // 0) | floor),
       (.branch // "-"), (.cwd // "-"), (.dirty // "x"), (.item.slug // "-"), (.item.canary // "-"), gateway_run]
    | map(tostring | if . == "" then "-" else gsub("[\t\n]"; " ") end) | @tsv' "$STATE_FILE" 2>/dev/null)
  [ -z "$acted" ] || state_refresh "$STATE_FILE" "$((acted + 1))" || true
}

# close_items_sample: the only-item step's named step, done. A row whose only blocker is its own queue
# item, still open with every phase done or queued (`close.items`, CLOSE_JQ's only-item step), once quiet
# FLEET_IDLE_CLOSE_MIN gets `agent-queue move <slug> done --status ok --if running --why ...` (a no-pr close records its why, ar-9097), so its close verdict
# reads now and close_sample closes it in the same pass (2026-11-18: agent-22 sat 7h on its item, nudged
# and never closed). Not manual (its verdict is keep, as is a fresh stay), not a worker's row (its queue is on its machine),
# AGENT_QUEUE_START=0 (the shepherd starts nothing; the close still queues the rows after its item, pull_after). agent-queue refuses an item with a partial landing or
# an open PR: that refusal is logged and left to the nudge and escalation, and tried again after FLEET_IDLE_CLOSE_MIN
# (a marker file in .item-close-failed/). A row that wakes itself (`wake`) keeps its item: its wake needs it. A red watch
# item whose watch still trips, or with no watch whose cause triage still lists (red_close_check), is refused with exit 6 (agent-queue AQ_EX_WATCH_OPEN): it is parked in review
# (`move <slug> review --if running`), as reap_close_ok parks one, so the session reads finished and reap closes the
# item once the watch reads OK (ar-7901). An item whose open PR waits on its validate item's verdict is refused
# with exit 7 (AQ_EX_VALIDATE_OPEN) and parked in review the same way; the verdict's agent-land closes it (ar-8576).
close_items_sample() {
  local sid target slug out rc why acted="" failed="$LEDGER/.item-close-failed"
  mkdir -p "$failed" 2>/dev/null
  while IFS=$'\t' read -r sid target slug; do
    case "$sid.$slug" in */*|*..*|.*|*.) continue ;; esac
    # A refused or failed move waits FLEET_IDLE_CLOSE_MIN before the next try: a lock held for a moment is
    # retried, and a refusal is logged once an hour, not at every check.
    [ -z "$(find "$failed/$sid.$slug" -mmin "-$FLEET_IDLE_CLOSE_MIN" 2>/dev/null)" ] || continue
    rc=0; out="$(AGENT_QUEUE_START=0 agent-queue move "$slug" done --status ok --if running --why "shepherd close: every phase of its plan is done or queued, nothing left to land" 2>&1)" || rc=$?
    case "$rc" in
      0) acted=$EPOCHSECONDS; cmd_log "close: $target: closed its item $slug, every phase is done or queued" >/dev/null ;;
      3) ;;   # the item left running meanwhile: nothing to close
      6 | 7) why="its watch still trips; reap closes it once the watch reads OK"
         case "$out" in *"whose cause"*) why="its cause is still red; reap closes it once triage no longer lists it" ;; esac
         [ "$rc" = 6 ] || why="its PR waits on its validate item's verdict, whose landing closes it"
         rc=0; AGENT_QUEUE_START=0 agent-queue move "$slug" review --if running >/dev/null 2>&1 || rc=$?
         case "$rc" in
           0) acted=$EPOCHSECONDS; cmd_log "close: $target: parked its item $slug in review, $why" >/dev/null ;;
           3) ;;   # the item left running meanwhile: nothing to park
           *) : > "$failed/$sid.$slug"; cmd_log "close: $target: its item $slug could not be parked in review ($why); the nudge carries it" >/dev/null ;;
         esac ;;
      *) : > "$failed/$sid.$slug"
         cmd_log "close: $target: could not close its item $slug ($(tail -n 1 <<<"$out" | cut -c1-200)); the nudge carries it" >/dev/null ;;
    esac
  # bounded: a numeric setting
  done < <(jq -r --argjson idle "$FLEET_IDLE_CLOSE_MIN" '(.sessions // [])[]
    | select(.host == null and ((.close.items // []) | length) > 0 and .wake == null
        and ((if .bucket == "PARKED" then (.idle_min // 0) else ([.idle_min // 0, .age_min // 0] | min) end) >= $idle)
        and all(.session_id, .target; type == "string" and . != "" and (test("[\t\n]") | not)))
    | . as $r | $r.close.items[] | [$r.session_id, $r.target, .] | @tsv' "$STATE_FILE" 2>/dev/null)
  [ -z "$acted" ] || state_refresh "$STATE_FILE" "$((acted + 1))" || true
}

# close_page <sid> <target> <fact>: the page for a window close that failed. Once per session: nothing
# escalates a DONE, LANDED or CHAT row any more (#2806), so this page is the only one it gets. One agent-notify
# refused is not recorded in .close-paged, so the next check tries it again.
close_page() {
  local sid="$1" target="$2" fact="$3" paged="$LEDGER/.close-paged"
  grep -qxF "$sid" "$paged" 2>/dev/null && return 0
  agent-notify -p high -k decision -t "$target: its window will not close" -r "tmux:$target" \
    "Closing the window of $target failed ($fact). Look at it and close it by hand." >/dev/null 2>&1 || return 0
  printf '%s\n' "$sid" >> "$paged"
  cmd_log "close-failed: $target: paged, closing its window failed ($fact)" >/dev/null
}

# still_quiet <host|-> <server/pane> <target>: exit 0 unless agent-panel, read now, shows the pane's
# session active under FLEET_IDLE_CLOSE_MIN ago. The verdict rests on idle readings the pass collected at
# its start, a minute or more before close_sample acts: hub/dotfiles:1 was closed at 18:19Z on 2026-11-30,
# within two minutes of the human typing into it. No row for the pane (its claude gone, or a list that
# failed) is no news of activity, so the verdict stands: a failed source already blinds the pass's own row.
still_quiet() {
  local out since
  out="$(pane_run "$1" agent-panel list --json 2>/dev/null)" || true
  since="$(jq -rn --arg p "$2" 'first(inputs | select(.pane == $p) | .idle_since // empty)' <<<"$out" 2>/dev/null)"
  [ -n "$since" ] || return 0
  [ $(( ($(date +%s) - since) / 60 )) -lt "$FLEET_IDLE_CLOSE_MIN" ] || return 0
  cmd_log "close: $3: active since this pass read it (idle since $(date -u -d "@$since" +%H:%MZ)), kept" >/dev/null
  return 1
}

# close_sample: the timer closer. Every row it reads already has a close verdict of now (CLOSE_JQ in
# fleet-sessions: quiet FLEET_IDLE_CLOSE_MIN, nothing that would lose work), so it re-proves none of it
# but the quiet, which still_quiet reads again right before it acts.
# - Empty prompt, nothing typed yet: claim (mark --close, once per session) and type /wind-down auto,
#   /wind-down quiet for CHAT. Typing is the one model-free way in; a SendMessage to another permission mode
#   waits unseen. A pane another send holds (exit 75) gives its claim back.
# - Prompt not typeable (a draft, a dialog, copy mode), nothing typed yet: close its window.
# - Typed FLEET_IDLE_CLOSE_MIN ago and still due (WINDOW, CLOSE_REFUSED_JQ): whatever it did with the
#   close (a red stopped it), it is quiet again with nothing to land: close it.
# A window closes only unshown, with Claude in front (an editor's buffer is not in the scrollback) and
# no turn running in its footer, by wind-down.sh close (scrollback, window, a reap that refuses a dirty
# tree), its own open asks set to reopen it first (logged once in .reopen-failed when one cannot be).
# A failed close is recorded in .close-failed (not tried again) and paged once (close_page). A worker's pane goes over
# ssh (pane_run). Having acted, it refreshes the document so cmd_due reads it.
close_sample() {
  local sid target pane close fact asks nasks host server cmd when now rc wdc how st mode att wa fg screen
  local acted="" failed="$LEDGER/.close-failed"
  local wd="${FLEET_WIND_DOWN:-$SHEPHERD_BIN/../src/tmux/wind-down.sh}"
  now="$(date +%s)"
  close_items_sample
  while IFS=$'\t' read -r sid target pane close fact asks nasks; do
    case "$sid" in */*|.|..) continue ;; esac
    host="$(pane_host "$target")"; server="$(pane_server "$target")"
    [ -n "$server" ] && [[ "$pane" == %* ]] || continue
    # Loaded and the roster read here, once, so the $(...) reads below inherit both.
    [ "$host" = - ] || pane_lib || continue
    st="$(pane_tmux "$host" "$server" display-message -p -t "$pane" '#{pane_in_mode} #{session_attached} #{window_active} #{pane_current_command}' 2>/dev/null)" || continue
    read -r mode att wa fg <<<"$st"
    screen="$(pane_tmux "$host" "$server" capture-pane -p -t "$pane" 2>/dev/null)" || continue
    how=""
    if [ "$close" = PARKED ]; then
      how="parked: its claude is gone and nothing is left to land, so there is no prompt to type into"
    elif [ "$close" = WINDOW ]; then
      when="$(stat -c %Y "$LEDGER/.closed/$sid" 2>/dev/null)" || continue
      [ $((now - when)) -ge $(( $FLEET_IDLE_CLOSE_MIN * 60 )) ] || continue
      how="still due ${FLEET_IDLE_CLOSE_MIN}m after its close was typed"
    elif [ "${mode:-1}" != 0 ] || ! idle_prompt "$screen"; then
      how="its prompt not idle (a draft, a dialog, tmux mode or an unreadable screen), kept in its saved scrollback"
    fi
    if [ -n "$how" ]; then
      # Shown (its session attached and its window the current one), not Claude in front, or a turn running.
      # tmux session_attached and window_active, read live here, are the live form of the row's `attached`; session-close-overdue skips such a row (ar-4271).
      [ "${att:-1}" != 0 ] && [ "${wa:-1}" = 1 ] && continue
      if [ "$close" != PARKED ]; then
        case "$fg" in claude|node) ;; *) continue ;; esac
        working_footer "$screen" && continue
      fi
      if grep -qxF "$sid" "$failed" 2>/dev/null; then close_page "$sid" "$target" "$fact"; continue; fi
      [ "$close" = PARKED ] || still_quiet "$host" "$server/$pane" "$target" || continue
      if ! reopen_own_asks "$sid" "$asks" "$nasks"; then
        if ! grep -qxF "$sid $asks" "$LEDGER/.reopen-failed" 2>/dev/null; then
          printf '%s %s\n' "$sid" "$asks" >> "$LEDGER/.reopen-failed"
          cmd_log "close: $target: its asks ($asks) could not be set to reopen it, so its window stays for the next check ($fact)" >/dev/null
        fi
        continue
      fi
      # On a worker, its own stowed wind-down.sh (not on PATH there either).
      wdc=("$wd"); [ "$host" = - ] || wdc=(sh -c 'exec "$HOME/.local/src/tmux/wind-down.sh" "$@"' wind-down)
      rc=0; pane_run "$host" "${wdc[@]}" close --server "$server" --pane "$pane" --sid "$sid" >/dev/null 2>&1 || rc=$?
      if [ "$rc" = 0 ]; then
        acted=$EPOCHSECONDS
        cmd_log "close: $target: closed its window, $how ($fact)" >/dev/null
      elif [ "$host" != - ] && [ "$rc" = 255 ]; then
        # ssh's own failure, not the close's: the next check tries again.
        cmd_log "close: $target: its machine did not answer over ssh; the next check closes its window ($fact)" >/dev/null
      else
        printf '%s\n' "$sid" >> "$failed"
        cmd_log "close: $target: closing its window failed ($fact)" >/dev/null
        close_page "$sid" "$target" "$fact"
      fi
      continue
    fi
    still_quiet "$host" "$server/$pane" "$target" || continue
    fleet-sessions mark --close "$sid" >/dev/null 2>&1 || continue
    cmd="/wind-down auto"; [ "$close" = CHAT ] && cmd="/wind-down quiet"
    # --wait 0: a pane another send holds is not waited on, so the screen just read is the one typed
    # into; nothing was typed, so the claim goes back and the next check types it.
    rc=0; pane_run "$host" agent-panel send --wait 0 --pane "$server/$pane" "$cmd" >/dev/null 2>&1 || rc=$?
    case "$rc" in
      0) acted=$EPOCHSECONDS; cmd_log "close: $target $close: typed $cmd ($fact)" >/dev/null ;;
      3) acted=$EPOCHSECONDS; cmd_log "close: $target $close: typed $cmd, but its Enter was not taken; the window close, ${FLEET_IDLE_CLOSE_MIN}m on if it is still due, carries it" >/dev/null ;;
      "$EX_TEMPFAIL") fleet-sessions mark --release "$sid" && acted=$EPOCHSECONDS
          cmd_log "close: $target $close: another send held its pane; the next check types it" >/dev/null ;;
      # ssh failed (255). A link dropped after the keys landed would see them typed twice, but by
      # then the pane is busy or gone, and the next check types only into an idle, empty prompt.
      255) fleet-sessions mark --release "$sid" && acted=$EPOCHSECONDS
          cmd_log "close: $target $close: its machine did not answer over ssh; the next check types it" >/dev/null ;;
      *) cmd_log "close: $target $close: marked, but typing $cmd failed ($rc); the window close, ${FLEET_IDLE_CLOSE_MIN}m on if it is still due, carries it" >/dev/null ;;
    esac
  done < <(jq -r "$FIN_JQ$CLOSE_NUDGE_JQ$CLOSE_REFUSED_JQ"'(.sessions // [])[]
    | (close_nudge // (if close_refused then "WINDOW" else null end)) as $close | select($close)
    | select(all(.session_id, .target, .pane; type == "string" and . != "" and (test("[\t\n]") | not)))
    | [.session_id, .target, .pane, $close, ((.fact // "-") | tostring | gsub("[\t\n]"; " ")),
       ([(.blockers // [])[] | strings | capture("^open ask (?<id>[A-Za-z0-9_-]+)$").id] | join(",") | if . == "" then "-" else . end),
       ((.asks // 0) | floor)]
    | @tsv' "$STATE_FILE" 2>/dev/null)
  [ -z "$acted" ] || state_refresh "$STATE_FILE" "$((acted + 1))" || true
}

# reopen_own_asks <sid> <ids|-> <asks>: set each of the session's open asks (comma separated) to
# reopen it on the answer, as the closing session itself would (CLAUDE_CODE_SESSION_ID names it to
# agent-ask). Fails when fewer ids were read than the row's `asks` counts, so an ask the blockers
# do not name is never left without its session, and on the first that cannot be set: answered
# meanwhile or no session named. An ask with its own resume counts as set: the answer runs it.
# `asks`, not `own_asks`: an ask a queue item holds (its ask:<id> tag) is in own_asks but not in the
# blockers, and needs no reopen: the queue restarts that item on the answer, so no `reopen:` line is
# written for it (ar-4271: lab/dotfiles-agent-4 refused its close every pass on ask poGHJB).
reopen_own_asks() {
  local id ids=()
  [ "$2" = - ] || IFS=, read -ra ids <<<"$2"
  [ "${#ids[@]}" -ge "${3:-0}" ] || return 1
  for id in "${ids[@]}"; do
    CLAUDE_CODE_SESSION_ID="$1" agent-ask reopen-on-answer "$id" >/dev/null 2>&1 || return 1
  done
}

# A session row's target is <server>/<session>:<window> here, <host>@<server>/... on a fleet worker
# (fleet-hosts.sh fleet_host_panel). pane_host -> the worker, or - for this machine; pane_server ->
# the tmux server; empty when the target names none.
pane_host() { local t="${1%%/*}"; [ "$t" != "$1" ] && [[ $t == *@* ]] && echo "${t%%@*}" || echo -; }

pane_server() { local t="${1%%/*}"; [ "$t" != "$1" ] || return 0; echo "${t#*@}"; }

# pane_run <host|-> <cmd...>: the command on the pane's machine, a worker's over the one ssh path.
# pane_tmux <host|-> <server> <tmux args...>: tmux on that machine's server.
# pane_lib: fleet-hosts.sh loaded and its roster read, in the calling shell, so subshells inherit both.
pane_lib() {
  declare -F fleet_host_run >/dev/null || . "${FLEET_HOSTS_LIB:-$SHEPHERD_BIN/../lib/fleet-hosts.sh}" || return 1
  fleet_hosts >/dev/null
}

pane_run() {
  local h="$1"; shift
  [ "$h" != - ] || { "$@"; return; }
  declare -F fleet_host_run >/dev/null || pane_lib || return 1
  fleet_host_run "$h" "$@"
}

pane_tmux() { local h="$1" s="$2"; shift 2; pane_run "$h" tmux -L "$s" "$@"; }

# pane_takes_keys <host|-> <server> <pane> -> exit 0 when the pane is in no tmux mode at an idle prompt.
# A pane on this machine in a mode (copy mode, the choose-tree picker, stacked) that no client shows,
# its session detached or its window not the current one, is left first with leave_mode (`copy-mode
# -q` resets every mode, where `send-keys -X cancel` does nothing in tree mode; ar-3949: hub/dotfiles:11
# sat skipped 4.5h). A shown pane keeps its mode, and a worker's pane in one is not touched (leave_mode
# runs tmux here). The caller has checked the pane quiet.
pane_takes_keys() {
  local h="$1" s="$2" p="$3" st mode att wa
  declare -F leave_mode >/dev/null || . "$SHEPHERD_BIN/../lib/tmux-pane.sh" || return 1
  st="$(pane_tmux "$h" "$s" display-message -p -t "$p" '#{pane_in_mode} #{session_attached} #{window_active}' 2>/dev/null)" || return 1
  read -r mode att wa _ <<<"$st"
  if [ "${mode:-1}" != 0 ]; then
    [ "$h" = - ] || return 1
    [ "${att:-1}" = 0 ] || [ "${wa:-1}" != 1 ] || return 1
    leave_mode "$s" "$p" || return 1
    # Not the verb "takeover": shepherd_stats counts that verb, and this line is no takeover (ar-4619).
    cmd_log "mode-left: $s/$p: left its tmux mode on an unwatched pane" >/dev/null
  fi
  idle_prompt "$(pane_tmux "$h" "$s" capture-pane -p -t "$p" 2>/dev/null)"
}

# cmd_say <ref> [--fact <fact>] <text>: a pass's nudge, typed into the row's pane by agent-panel send
# (the one typer, under its pane lock) on the row's machine (pane_run), then claimed with
# fleet-sessions mark. The mark comes after the send, not before as for a SendMessage, so a worker that
# did not answer leaves the row unmarked for the next pass instead of nudged with nothing delivered
# (ar-3987). <ref> is <host>@<server>/%<pane> or a row's target, matched in the state document.
cmd_say() {
  local ref="${1:-}" fact="" text row sid target pane own host server
  shift || true
  if [ "${1:-}" = --fact ]; then fact="${2:-}"; shift 2 || true; [ -n "$fact" ] || die "say: --fact needs a fact"; fi
  text="${1:-}"
  [ -n "$ref" ] && [ -n "$text" ] && [ $# -eq 1 ] || die 'usage: fleet-shepherd say <host>@<server>/%<pane>|<target> [--fact <fact>] "<text>"'
  [ "$text" != "<the nudge>" ] || die "say: write the nudge in place of <the nudge> (the shepherd skill's message for its fact)"
  [ -r "$STATE_FILE" ] || die "no state document at $STATE_FILE"
  row="$(jq -r --arg r "$ref" "$SAY_JQ"'[(.sessions // [])[] | select((.target | type) == "string") | select(.target == $r or say_ref == $r)]
    | if length == 1 then .[0] | [.session_id, .target, .pane, .fact]
        | map(. // "" | tostring | gsub("[\t\n]"; " ") | if . == "" then "-" else . end) | @tsv
      else length end' "$STATE_FILE")" || die "unreadable state document $STATE_FILE"
  case "$row" in
    0) die "say: no session row is $ref in $STATE_FILE" ;;
    *$'\t'*) ;;
    *) die "say: $row session rows match $ref; name its pane, <host>@<server>/%<pane>" ;;
  esac
  IFS=$'\t' read -r sid target pane own <<<"$row"
  [ -n "$fact" ] || fact="$own"
  [ "$sid" != - ] && [ "$fact" != - ] || die "say: the row $ref has no session id or fact to mark"
  host="$(pane_host "$target")"; server="$(pane_server "$target")"
  [ -n "$server" ] && [[ "$pane" == %* ]] || die "say: $target has no tmux pane to type into"
  [ "$host" = - ] || pane_lib || die "say: cannot load the fleet hosts library"
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  # One say at a time, and the ledger (not the state document, a minute old) read under that lock, so a retry or a second call before the document refreshes types nothing twice.
  # The nudge starts with its typed-prefixes.conf line, or it reads as the human: agent-ask settle-session took one for the human's answer and dropped the session from its ask (ar-6756).
  ( flock 9; say_send "$sid" "$target" "$pane" "$host" "$server" "$fact" "Shepherd nudge: $text" ) 9>"$LEDGER/say.lock"
}

# say_send <sid> <target> <pane> <host|-> <server> <fact> <text>: cmd_say's send and mark, under its lock.
say_send() {
  local sid="$1" target="$2" pane="$3" host="$4" server="$5" fact="$6" text="$7" rc=0
  if fleet-sessions nudged "$sid" "$fact"; then
    echo "fleet-shepherd: $target was already nudged for this fact; nothing sent" >&2; return 1
  fi
  # ssh's own 255 is told apart from a pane that cannot take keys: only the first is `unreachable`.
  pane_tmux "$host" "$server" display-message -p -t "$pane" '#{pane_id}' >/dev/null 2>&1 || rc=$?
  if [ "$host" != - ] && [ "$rc" = 255 ]; then echo "unreachable: $host"; return "$EX_TEMPFAIL"; fi
  [ "$rc" = 0 ] || { echo "fleet-shepherd: say: $target: its pane $pane is gone" >&2; return 2; }
  if ! pane_takes_keys "$host" "$server" "$pane"; then
    echo "busy: $target: its prompt takes no keys (a draft, a dialog, a mode or a turn running); nothing sent"; return "$EX_TEMPFAIL"
  fi
  rc=0; pane_run "$host" agent-panel send --wait 0 --pane "$server/$pane" "$text" >/dev/null 2>&1 || rc=$?
  case "$rc" in
    0) fleet-sessions mark "$sid" "$fact" >/dev/null || { echo "fleet-shepherd: $target: sent, but its mark was not recorded" >&2; return 4; }
       echo "said: $target" ;;
    3) echo "fleet-shepherd: $target: typed, but its Enter was not taken; the text waits in its input box, unmarked" >&2; return 3 ;;
    "$EX_TEMPFAIL") echo "busy: $target: another send holds its pane; nothing typed"; return "$EX_TEMPFAIL" ;;
    255) [ "$host" = - ] || { echo "unreachable: $host"; return "$EX_TEMPFAIL"; }
         echo "fleet-shepherd: $target: typing failed (exit 255)" >&2; return 1 ;;
    *) echo "fleet-shepherd: $target: typing failed (exit $rc)" >&2; return 1 ;;
  esac
}

# working_footer <screen> -> exit 0 when the footer, the lines below the last rule, says a turn runs ("esc to
# interrupt", its head, as a narrow pane cuts it). Only the footer: the conversation above can quote
# the words (3e7d9635 sat closable 11h on one). A screen with no rule is read whole.
working_footer() {
  awk '/^─/ { n = NR } { l[NR] = $0 }
    END { for (i = n + 1; i <= NR; i++) if (index(l[i], "esc to inter")) f = 1; exit !f }' <<<"$1"
}

# idle_prompt <screen> -> exit 0 only on Claude's input box (the lines between the screen's last two
# rules, the top one may carry the session's name) holding nothing but the prompt glyph, with no turn
# running. A draft, a ghost suggestion, a dialog or a screen it cannot read all fail. The one text Claude Code itself puts in
# the box after an API Error, "Resend your message to try again", is a hint, not a draft: the box holding only it is idle, so the
# nudge types over it (ar-8599). A draft that merely contains the words is still a draft.
idle_prompt() {
  working_footer "$1" && return 1
  awk -v nb=$'\xc2\xa0' '
    { l[NR] = $0 }
    /^───/ && /─ *$/ { r2 = r1; r1 = NR }
    END {
      if (!r2 || r1 - r2 < 2) exit 1
      for (i = r2 + 1; i < r1; i++) { s = l[i]; gsub(/❯/, "", s); gsub(nb, " ", s); out = out s }
      sub(/^[ \t]+/, "", out); sub(/[ \t]+$/, "", out)
      if (out == "Resend your message to try again") out = ""
      exit (out ~ /[^ \t]/)
    }' <<<"$1"
}

# shared_quarantine: main's quarantine entries that have not ended, as one JSON array. A lane
# whose last read failed is skipped: its entries may have left main since.
shared_quarantine() {
  jq -c --arg today "$(date +%F)" '[.repos[]? | select(.error == null) | .report.tests[]?
    | select((.ends // "") >= $today)]' "$FLEET_SHEPHERD_QUARANTINE" 2>/dev/null || echo '[]'
}

# shared_owners <test>: what owns it, from the items in $active and the entries in $quarantine.
shared_owners() {
  # bounded: a number or flag with a null or zero default
  jq -rn --arg proj "$FLEET_SHARED_RED_PROJECT" --arg t "${1%%(*}" --arg full "$1" --argjson q "${quarantine:-[]}" "$SHARED_OWNER_JQ" <<<"$active" 2>/dev/null
}

# shared_class <test>: the class a test method is in, parameters off; empty unless the name is
# Namespace.Class.Method, so a class or namespace that failed whole is not read as one.
shared_class() {
  local t="${1%%(*}"
  [[ "$t" == *.*.* ]] || return 0
  t="${t%.*}"; echo "${t##*.}"
}

# shared_class_owners <class>: the live items that own a red in that class (SHARED_CLASS_JQ).
shared_class_owners() {
  jq -rn --arg proj "$FLEET_SHARED_RED_PROJECT" --arg c "$1" "$SHARED_CLASS_JQ" <<<"$active" 2>/dev/null
}

# shared_sibling_owners <class> [<fact>]: the owners on record for the other live episodes of that
# class, from $rows and $SHARED_ITEMS; a quarantine row owns only its own test.
shared_sibling_owners() {
  local f t o
  [ -n "$1" ] || return 0
  while IFS=$'\t' read -r f t _; do
    [ -n "$f" ] && [ "$f" != "${2:-}" ] && [ "$(shared_class "$t")" = "$1" ] || continue
    o="$(awk -F'\t' -v f="$f" '$1 == f { s = $2 } END { print s }' "$SHARED_ITEMS")"
    case "$o" in '' | row:*) ;; *) printf '%s\t%s\n' "$o" "$t" ;; esac
  done <<<"$rows"
}

# shared_class_owned <owner> <test> <fact>: whether that owner holds the test through its class, the
# predicate shared_class_owner files by and the keep loop keeps by: a live item of the class
# (SHARED_CLASS_JQ), or one that still owns a sibling episode outright.
shared_class_owned() {
  local c o t
  c="$(shared_class "$2")"
  [ -n "$c" ] || return 1
  grep -qxF -- "$1" <<<"$(shared_class_owners "$c")" && return 0
  while IFS=$'\t' read -r o t; do
    [ "$o" = "$1" ] && grep -qxF -- "$1" <<<"$(shared_owners "$t")" && return 0
  done < <(shared_sibling_owners "$c" "$3")
  return 1
}

# shared_class_owner <class>: the one owner a red in that class goes to, or nothing, from $rows,
# $SHARED_ITEMS, $active and $board (shared_board_read, which the caller runs).
shared_class_owner() {
  local c="$1" o
  [ -n "$c" ] || return 0
  o="$(shared_sibling_owners "$c" | awk -F'\t' 'NR==1 { print $1 }')"
  [ -z "$o" ] || { echo "$o"; return; }
  o="$(shared_class_owners "$c" | awk 'NR==1')"
  [ -z "$o" ] || { echo "$o"; return; }
  [ -n "$board" ] || return 0
  # bounded: the rows of the active sessions, a few dozen
  jq -r --arg c "$c" --arg p "$FLEET_SHARED_RED_PROJECT" --argjson worked "$(jq -sc '[.[].row // empty]' <<<"$active" 2>/dev/null || echo '[]')" \
    "$SHARED_CLASS_ROW_JQ" <<<"$board" 2>/dev/null | awk 'NR==1'
}

# shared_board_read [--again]: $board from `notes board --json`, read once a sample unless --again
# (a row filed since the read); a board that cannot be read leaves it as it was.
shared_board_read() {
  local b
  [ "${1:-}" = --again ] || [ -z "$board_read" ] || return 0
  board_read=1
  b="$(notes board --json 2>/dev/null)" && [ -n "$b" ] && board="$b"
  return 0
}

# shared_row_profile <project:id>: the notes profile an open row of $board is on, or nothing.
shared_row_profile() {
  jq -r --arg p "${1%%:*}" --arg k "${1#*:}" 'first(.rows[]? | select(.project == $p and .id == $k) | .profile) // empty' <<<"${board:-null}" 2>/dev/null
}

# shared_fold <owner> <class> <reason>: append a red's evidence to the owner of its class. A queued
# item is retasked, so its session is briefed with it and its row says it too; a started item or a
# board-only row gets it as a detail line on its row, the record. Logged either way.
shared_fold() {
  local o="$1" c="$2" reason="$3" line item row="" prof out="" a
  line="Also red on several branches at once, $(date +%F): $reason. fleet-shepherd appended it here, as one owner per test class (ar-5285)."
  case "$o" in
    board:*) row="${o#board:}" ;;
    *) item="$(jq -cn --arg s "$o" 'first(inputs | select(.slug == $s)) // empty' <<<"$active" 2>/dev/null)"
       if [ -z "$item" ]; then
         # filed this sample: the queue read before the add does not have it
         a="$(agent-queue list --json --state active 2>/dev/null)" && [ -n "$a" ] && active="$a"
         item="$(jq -cn --arg s "$o" 'first(inputs | select(.slug == $s)) // empty' <<<"$active" 2>/dev/null)"
       fi
       if [ "$(jq -r '.state // empty' <<<"$item")" = queued ] &&
          out="$(agent-queue retask "$o" "$(jq -r '.task // empty' <<<"$item")"$'\n\n'"$line" 2>&1)"; then
         cmd_log "shared red: $reason; appended to $(shared_owner_name "$o"), which owns a red in $c" >/dev/null
         return 0
       fi
       row="$(jq -r '.row // empty' <<<"$item")" ;;
  esac
  if [ -n "$row" ]; then
    prof="$(shared_row_profile "$row")"
    [ -n "$prof" ] || { shared_board_read --again; prof="$(shared_row_profile "$row")"; }
    if [ -n "$prof" ] && out="$(notes --profile "$prof" ptask "${row%%:*}" --agent edit "${row#*:}" --detail "$line" 2>&1)"; then
      cmd_log "shared red: $reason; appended to $(shared_owner_name "$o")${item:+ on its row ${row#*:}}, which owns a red in $c" >/dev/null
      return 0
    fi
    [ -n "$prof" ] || out="row ${row#*:} is not open on the board"
  fi
  cmd_log "shared red: $reason; owned by $(shared_owner_name "$o") for its class $c, but the evidence could not be appended: ${out:-it has no board row}" >/dev/null
}

# shared_owner_name <owner>: an owner as a reader names it.
shared_owner_name() {
  case "$1" in
    row:*) echo "board row ${1#row:} (quarantined on main)" ;;
    board:*) local r="${1#board:}"; echo "board row ${r#*:} on ${r%%:*}" ;;
    *) echo "queue item $1" ;;
  esac
}

# shared_board_owner <board:project:id>: what a filed board row is now, from $active and $board
# (shared_sample reads the board once): the item dispatch made of the row, else the row while it
# is open, else nothing (closed or dropped). A board that could not be read keeps the row.
shared_board_owner() {
  local r="${1#board:}" item
  item="$(jq -rn --arg r "$r" 'first(inputs | select(.row == $r) | .slug) // empty' <<<"$active")"
  [ -z "$item" ] || { echo "$item"; return; }
  [ -n "$board" ] || { echo "$1"; return; }
  jq -e --arg p "${r%%:*}" --arg k "${r#*:}" 'any(.rows[]?; .project == $p and .id == $k)' <<<"$board" >/dev/null && echo "$1"
}

shared_sample() {
  local fact test reason cm cls active quarantine slug out why keep rows now board="" board_read=""
  touch "$SHARED_ITEMS" 2>/dev/null || return 0
  active="$(agent-queue list --json --state active 2>/dev/null)" || return 0
  # One read of the board (every open row, every profile) a sample, only while a row owns a red.
  ! grep -q $'\tboard:' "$SHARED_ITEMS" || { board="$(notes board --json 2>/dev/null)" && board_read=1; } || board=""
  quarantine="$(shared_quarantine)"
  rows="$(jq -r '(.shared // [])[] | select(.escalated | not) | [.fact, .test, .reason] | @tsv' "$STATE_FILE" 2>/dev/null)" || return 0
  # Keep the mappings of the document's live facts whose item still owns the test. A queue that
  # reads empty proves no owner gone, so it keeps every mapping and only files for the rest.
  [ -n "$active" ] && keep="$(while IFS=$'\t' read -r fact test reason; do
      slug="$(awk -F'\t' -v f="$fact" '$1 == f { s = $2 } END { print s }' "$SHARED_ITEMS")"
      [ -n "$fact" ] && [ -n "$slug" ] || continue
      now="$slug"
      case "$slug" in board:*) now="$(shared_board_owner "$slug")" ;; esac
      if [ -n "$now" ] && [ "$now" = "$slug" ] && [ "${slug#board:}" != "$slug" ]; then
        printf '%s\t%s\n' "$fact" "$slug"
      elif [ -n "$now" ] && { grep -qxF -- "$now" <<<"$(shared_owners "$test")" || shared_class_owned "$now" "$test" "$fact"; }; then
        [ "$now" = "$slug" ] || cmd_log "shared red: $test is owned by queue item $now, started from $(shared_owner_name "$slug")" >/dev/null
        printf '%s\t%s\n' "$fact" "$now"
      else
        cmd_log "shared red: $test is no longer owned by $(shared_owner_name "$slug"): it landed, is low, does not name the test, or its quarantine ended" >/dev/null
      fi
    done <<<"$rows")" &&
    { printf '%s' "${keep:+$keep$'\n'}" > "$SHARED_ITEMS.tmp" && mv "$SHARED_ITEMS.tmp" "$SHARED_ITEMS"; }
  while IFS=$'\t' read -r fact test reason; do
    [ -n "$fact" ] || continue
    awk -F'\t' -v f="$fact" '$1 == f { found = 1 } END { exit !found }' "$SHARED_ITEMS" && continue
    cm="${test%%(*}"; cm="$(awk -F. '{ print (NF > 1 ? $(NF - 1) "." : "") $NF }' <<<"$cm")"
    slug="$(shared_owners "$test" | awk 'NR==1')"
    if [ -z "$slug" ]; then
      cls="$(shared_class "$test")"
      [ -z "$cls" ] || shared_board_read  # here, not in the subshell below, so a sample reads it once
      slug="$(shared_class_owner "$cls")"
      if [ -n "$slug" ]; then
        shared_fold "$slug" "$cls" "$reason"
        printf '%s\t%s\n' "$fact" "$slug" >> "$SHARED_ITEMS"
        continue
      fi
      out="$(agent-queue add --priority high --from shepherd --project "$FLEET_SHARED_RED_PROJECT" --tags '#size/s' \
        --slug "shared-red-$cm" --repeat --title "fix(test): $cm red on several branches at once" \
        "$reason. One test red on several branches at once is a shared cause, not any one branch's work, and every branch gates again into it until it is owned. You own it: reproduce $test on a clean origin/main first. If it fails there, land a quarantine line for it in config/ci/quarantine.txt (an expiry and this item's board row, docs/operations/ci.md rule 5) through a normal gate, then fix the cause and remove the line. If it passes on main, it is the branches' shared base (a pin, an asset): name it on the agent board and close this item." 2>&1)"
      # A queued add prints `<state> <slug> -> <item file>`; a board-only one (agent-queue overflow_row)
      # `held <slug> -> <board>:<id>`, and that row owns the test until dispatch starts it. An `inboxed <slug>
      # -> inbox` add filed its row to the outbox and queued nothing, so it owns nothing: read as an item, it
      # told every branch to wait on an item that never existed (5h STALLED, 2026-12-01, ar-5878).
      slug="$(sed -n '/^inboxed /q;/^held [^ ]* -> \([^ ]*:[^ ]*\).*/{s//board:\1/p;q;};/^[a-z]* \([^ ]*\) -> .*/{s//\1/p;q;}' <<<"$out")"
      why="${out##*: }"
      ! grep -q '^inboxed ' <<<"$out" || why="its row went to the outbox, not the queue, so no item owns it until inbox-triage files that row"
      if [ -z "$slug" ]; then
        # taken, slugs being cut to 40 characters: another test's item, or this one's at low
        slug="$(sed -n '/.*already in the queue: /{s///p;q;}' <<<"$out")"
        [ -z "$slug" ] || grep -qxF -- "$slug" <<<"$(shared_owners "$test")" || slug=""
      fi
    fi
    [ -n "$slug" ] || { cmd_log "shared red: could not file an owner for $test: $why" >/dev/null; continue; }
    printf '%s\t%s\n' "$fact" "$slug" >> "$SHARED_ITEMS"
    cmd_log "shared red: $reason; owned by $(shared_owner_name "$slug")" >/dev/null
  done <<<"$rows"
}

# Nothing to move and nothing working is the settled fleet: page that once, as the skill's
# settled rule does, so a quiet fleet still says it is quiet.
shepherd_settle() {
  local working
  # The Sessions card's Working part (hub_core::cards::sessions), every host and less the fleet's own
  # sessions such as this one: counted in hub-core, not over the state document here. A figure that
  # cannot be read is not a quiet fleet, so it does not settle.
  # Once settled, a pass only watches for work coming back, so it reads the cached figure (a hub
  # read is about 10s); the page itself waits for a fresh one.
  if [ -e "$LEDGER/.settled" ]; then
    working="$(hub-figure sessions_working 2>/dev/null)" || working=1
    [ "${working:-1}" -gt 0 ] && rm -f "$LEDGER/.settled"
    return 0
  fi
  working="$(hub-figure --fresh sessions_working 2>/dev/null)" || working=1
  [ "${working:-1}" -gt 0 ] && return 0
  : > "$LEDGER/.settled"
  # The count is the Needs you card's Only you part (hub_core::home::ONLY_YOU): Home's rows less
  # what a machine can answer, counted in hub-core, not filtered here. "?" when unread.
  local n
  n="$(hub-figure --fresh needs_only_you)" || n="?"
  agent-notify -p normal -t shepherd -r "file:$LEDGER/log.md" "fleet settled: $n need you; rundown in $LEDGER/log.md" || true
}

# cmd_budget <task text>: its size and budget, for the session page
cmd_budget() {
  [ $# -eq 1 ] || die "usage: fleet-shepherd budget <task text>"
  item_budget "$(jq -n --arg task "$1" '{$task}')"
}
