# shellcheck shell=bash
# fleet-sessions lib/collect.sh: The full pass that builds one row per session (collect and the collect_* helpers it calls row by row), plus the main, nightly, checkout and shared rows.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").


# collect_sources: read the queue and the panel into collect's locals (qjson qhand qheld qitems items panel off qblind restored, and q_index's), by dynamic scope.
# The queue is read once, into $CACHE/qall, and indexed (q_index) for the rows' slices (q_row); the PR store's checks too (prs_prefetch).
collect_sources() {
  PROC_SNAP="$CACHE/procs"   # live_wait reads /proc into it on its first call
  store_tops
  off="$(off_default_checkouts)"
  # A week of done items too: a session whose item finished, was requeued or moved to another
  # session has to see that, or it reads as never started (ar-343).
  # A failed read (agent-queue exits 1 with nothing when its lock stays busy past LOCK_WAIT) is not
  # "no items": every row reads its item through item_of, so each row is blind (ar-2839).
  agent-queue list --json --state all --since "$(date -d "$FLEET_ITEM_DAYS days ago" +%F)" > "$CACHE/qall" 2>/dev/null \
  || { unreadable agent-queue; qblind=1; }
  q_index "$CACHE/qall"
  prs_prefetch
  qjson="$(jq -c 'select(.state != "done")' "$CACHE/qall" 2>/dev/null)"
  # The few items of a doc+ask kind that filed their report and ask (handoff_of): read once, not per row.
  qhand=""
  [ ! -r "$KINDS" ] || qhand="$(jq -c --slurpfile k "$KINDS" '
  select((.type // "") as $t | $t != "" and $k[0][$t].exit == "doc+ask" and (.report // "") != "" and (.ask // "") != "")' "$CACHE/qall" 2>/dev/null)"
  # The asks a live item holds through its ask:<id>[=<option>] tag, "<ask id>\t<the item's sessions>". That item
  # carries the ask on, so it is no longer an open question of the session it took it from, whatever state the
  # item reaches before the answer (ar-764); handed_asks says which sessions those are.
  qheld="$(jq -r '(.sessions // "") as $s | (.tags // "") | splits("\\s+")
  | select(startswith("ask:")) | .[4:] | sub("=.*"; "") | "\(.)\t\($s)"' <<<"$qjson" 2>/dev/null)"
  # "<state>\t<session>\t<sessions>\t<slug>\t<finished epoch>\t<pr>\t<outcome: agent-queue stamps it on every close>\t<host>" per item, for item_of.
  qitems="$(jq -r '[.state, (.session // "" | if . == "" then "-" else . end),
    (.sessions // "" | if . == "" then "-" else . end), .slug,
    (.finished // "" | fromdateiso8601? // 0),
    (.pr // "" | tostring | sub(".*#"; "") | if . == "" then "-" else . end),
    (.outcome // "" | if . == "" then "-" else . end),
    (.host // "" | if . == "" then "-" else . end)] | map(tostring) | @tsv' "$CACHE/qall" 2>/dev/null)"
  # "<slug>\t<project>: <slug>" for each item dispatch started in a tmux session: the [dispatch:] tag.
  items="$(jq -r <<<"$qjson" '
  select(.state != "queued" and ((.session // "") | contains(":")))
  | "\(.slug)\t\(.project): \(.slug[:60])"' 2>/dev/null)"
  # A pass that could not read a source says so in $CACHE/unreadable, and marks the rows it feeds
  # in $CACHE/blind (keep_blind), so tick never logs a blink (a session "gone", a PR "-") as a change.
  # The local agent-panel feeds every row, parked ones included (parked_lines reads it): a failure
  # that printed nothing is "*"; exit 3 with rows is a gap, "+", like a remote one.
  # Exit 3 (a read with a gap) still prints the rows it read; they are kept, and the pass is named.
  # Every harness (claude, codex, opencode, agy) is a row, busy or idle by agent-panel's one activity reading,
  # its session id as session_id, so item_of joins it by sessions: like a Claude. No harness branch here.
  local prc=0
  panel="$("${AGENT_PANEL:-agent-panel}" list --json 2>/dev/null)" || prc=$?
  if [ "$prc" -ne 0 ]; then
  unreadable agent-panel
  if [ "$prc" -eq 3 ] && [ -n "$panel" ]; then echo + >> "$CACHE/blind"; else echo '*' >> "$CACHE/blind"; fi
  fi
  restored="$(restored_panes "$panel")"
}

# q_index <queue jsonl>: index the pass's one queue read into collect's locals, by dynamic scope: qline (each item's JSON
# line, in queue order), qvalid (its validate: slug by line), qidx (the line numbers of each slug, associative) and
# qlive (the line numbers of every item not done).
# A row reads its slice (q_row), never the whole file: a week of items is 3,500 lines and 7.5 MB, and each row passed it
# through arguments and here-strings into ten jq calls, 45s of a 61-row pass (ar-6918). The \x1f split keeps an empty
# validate: a field (a tab IFS would fold it), and tojson holds no raw \x1f. A file, not a pipe: read buffers a file.
q_index() {
  local i=0 st slug v json
  qline=() qvalid=() qlive="" qidx=()
  jq -r '"\(.state // "")\u001f\(.slug // "")\u001f\(.validate // "")\u001f\(tojson)"' "$1" > "$CACHE/qindex" 2>/dev/null || :
  while IFS=$'\x1f' read -r st slug v json; do
    qline[i]="$json" qvalid[i]="$v"
    [ "$st" = "done" ] || qlive+=" $i"
    [ -z "$slug" ] || qidx["$slug"]+=" $i"
    i=$((i + 1))
  done < "$CACHE/qindex"
  rm -f "$CACHE/qindex"
}

# q_row <comma list of a row's item slugs|-> -> the queue lines a row's readers can join, in queue order: every item not
# done, every item of those slugs, and the item each of them names as its validate:. Each per-row reader selects from
# these alone (a live state, an own slug, or the own item's validate item), so its first() picks what it would in the
# whole queue.
q_row() {
  local -a pick=() own=()
  local s i j
  for i in $qlive; do pick[i]=1; done
  [ "${1:--}" = - ] || IFS=, read -ra own <<<"$1"
  for s in "${own[@]}"; do
    [ -n "$s" ] || continue
    for i in ${qidx[$s]-}; do
      pick[i]=1
      [ -z "${qvalid[i]}" ] || for j in ${qidx[${qvalid[i]}]-}; do pick[j]=1; done
    done
  done
  for i in "${!pick[@]}"; do printf '%s\n' "${qline[i]}"; done
}

# q_items <slug> -> every queue line of that slug, in queue order.
q_items() {
  local i
  [ -n "${1:-}" ] || return 0
  for i in ${qidx[$1]-}; do printf '%s\n' "${qline[i]}"; done
}

# collect_fields <line>: the panel row's own fields and its transcript time-use, read into the row locals.
collect_fields() {
  # The separator is a unit separator, not a tab: read collapses an empty tab-separated field and
  # shifts every later one left, so a park ledger with no cwd put plan_file's "-" in ctx and
  # json_rows died on it (ar-1500). A number a source left empty or null is 0.
  IFS=$'\x1f' read -r target pane status plan sid cwd since ctx planf started cpid host cwin shown mman wwait wend < <(jq -r '
    def s: (. // "") | tostring | gsub("[\n\u001f]"; " ");
    def n: tonumber? // 0;
    [(.target | s), ((.pane // "") | sub(".*/"; "") | s), (.status | s),
    (if .plan_mode then 1 else 0 end), (.session_id | s), (.cwd | s), (.idle_since | n), (.context_tokens | n),
    (.plan_file | s | if . == "" then "-" else . end), (.started_at | s | if . == "" then "-" else . end), (.pid | n),
    (.host | s | if . == "" then "-" else . end),
    (.context_window | n), (if .attached then 1 else 0 end), (if .manual_mode then 1 else 0 end),
    (if (.host | s) != "" and (.wait | type) == "object" then .wait | tojson else "" end),
    (if (.host | s) != "" then (.end | s) else "" end)] | join("\u001f")' <<<"$line")
  # A worker's session: its cwd, pid, plan file and panes are paths and ids on that machine, so
  # nothing here reads them (a worktree of the same name here is another session's). Its row says
  # what its agent-panel says; its PR is its queue item's.
  [ "$host" = - ] || planf=-
  # wwait, the last field: a worker row's live processes, read on the worker (wp_wait); empty for a local row, which
  # reads /proc here.
  edited="$(jq -r '.edited_files // [] | .[]' <<<"$line")"
  # read splits on tabs and collapses an empty field, so every text field here is - when empty.
  IFS=$'\t' read -r transcript work jobs human parked compactions topic doing said gate test ojob acct mdl harn < <(jq -r '
    def text: (. // "") | if . == "" then "-" else gsub("[\t\n]"; " ") end;
    [(.transcript | text), (.time_use.work_min // 0), (.time_use.jobs_min // 0), (.time_use.human_min // 0),
     (.time_use.parked_min // 0), (.compactions // 0), (.summary | text), (.doing | text), (.said | text),
     (.time_use.gate_min // 0), (.time_use.test_min // 0), (.open_job | text), (.account | text), (.model | text), (.harness | text)]
    | map(tostring) | join("\t")' <<<"$line")
}

# collect_waits: the plan-mode and live-wait reading, the session's PRs and landed list, its idle minutes.
collect_waits() {
  # plan_mode alone is only a mode: an idle session in it with no plan written is not waiting
  # on anyone (2026-11-06 hub/dotfiles:1 read NEEDS for an unsent draft). An approval is open
  # only while the dialog is: status waiting with ExitPlanMode as the last tool call. `doing`
  # outlives the dialog (a rejected plan leaves it), so it counts only together with waiting.
  # The mode itself still keeps the session open (the close verdict's in_plan_mode, ask 4RSfMg).
  inplan="$plan"
  if [ "$plan" = 1 ] && { [ "$status" != waiting ] || [[ "$doing" != ExitPlanMode* ]]; }; then plan=0; fi
  # A gate or test running in the worktree is a wait whatever the transcript's open job says. A worker's row reads the
  # processes its worker listed (wwait); watched_gate and self_wait read a transcript and a process tree only this machine has.
  live=""
  # close --self runs inside the session's own Bash call, still open in its transcript, so a gate or test open job can be
  # that call, classed by its command: a `gh pr view` beside it read gate, handed_off refused the PR's lander, and
  # unity-core-playground-agent-24 read keep "land it" (ar-8415). Its live processes are the fact (live_wait skips this
  # pass's ancestors), and no transcript probe (watched_gate) reads it; an agent or human job is no Bash call and stays.
  local self=""; [ "$host" = - ] && [ "$sid" = "${CLOSE_SELF:-}" ] && self=1
  if [ -n "$self" ] && { [ "$ojob" = gate ] || [ "$ojob" = test ]; }; then live="$(live_wait "$cwd" "$cpid")"; ojob="${live:-none}"; fi
  if { [ "$host" = - ] || [ -n "$wwait" ]; } && [ "$status" = shell ] && { [ "$ojob" = jobs ] || [ "$ojob" = none ] || [ "$ojob" = gate ]; }; then
    live="$(live_wait "$cwd" "$cpid" "$wwait")"; [ -n "$live" ] || [ "$ojob" = gate ] || [ "$host" != - ] || [ -n "$self" ] || live="$(watched_gate "$transcript" "$cwd")"
    # watched_gate: a pgrep loop on a gate outside the claude's tree is its wait (ar-2121); a transcript job that already reads gate keeps its class: the probes only add the queue case
    [ "$ojob" != gate ] || [ "$live" = queue ] || live=""
    ojob="${live:-$ojob}"
  fi
  # A shell waiting on itself is hung whatever the transcript's open job says: its command line may
  # read as a gate. A live gate or test process found above outranks it. An event wait (a tail --pid or a gh event listen
  # on another process) only names a shell the transcript could not class: a gate's keeps its own; an ended loop hides none.
  if [ "$host" = - ] && [ "$status" = shell ] && [ "$ojob" != agent ] && { [ -z "$live" ] || [ "$live" = ended ]; }; then
    live="$(self_wait "$cpid")"
    [ "$live" != wait ] || [ "$ojob" = jobs ] || [ "$ojob" = none ] || live=""
    ojob="${live:-$ojob}"
  fi
  prs="$(session_prs "$transcript")"
  landed="$(jq -r 'if any(.state == "MERGED") and all(.state != null and .state != "OPEN")
    then map(select(.state == "MERGED") | "#\(.number)") | join(",") else "-" end' <<<"$prs")"
  tsess="${target#*/}"; tsess="${tsess%:*}"
  idle=$(( (now - since) / 60 )); dlive="$(detached_gate "$host" "$status" "$idle" "$ojob" "$cwd" "$cpid" "$target" "$panel" "$wwait")"; detached="${dlive:+none}"; ojob="${dlive:-$ojob}"
  bidle="$(gate_log_idle "$host" "$([ -n "$dlive" ] && echo detached || echo "$status")" "$ojob" "$cwd" "$idle" "$transcript" "$wwait")"; age=-; [[ "$started" =~ ^[0-9]+$ ]] && age=$(( (now - started) / 60 ))
}

# collect_asks: the session's queue item, its own asks, and a handed-off doc ask (locals solo item are the caller's).
collect_asks() {
  solo="$(jq -r --arg k "${target%:*}" 'select((.target | sub(":[^:]*$"; "")) == $k) | .target' <<<"$panel" 2>/dev/null | wc -l)"
  item="$(item_of "$qitems" "$sid" "${target%%/*}:$tsess" "$solo" "$started")"
  # Every ask this session filed and nobody answered (ownask), the ones a queue item carries on included, and its
  # item's earlier sessions' (item_asks): the session may close (bucket), and the close verdict says whether its
  # window must stay open for the answer (the close step "its own asks are its only blockers"). askids: still its own, held_asks' too.
  local held ownids; held="$(held_asks "$qjson" "$item")"; ownids="$({ asks_for "$sid"; item_asks "$qjson" "$item" "$sid" "$panel"; printf '%s\n' "$held"; } | grep . | sort -u)"
  ownask=0; [ -n "$ownids" ] && ownask="$(wc -l <<<"$ownids")"; ownask=$((ownask + 0))
  local handed; handed="$(handed_asks "$qheld" "$sid" | grep -vxF -f <(printf '%s\n' "$held") || true)"
  askids="$(grep . <<<"$ownids" | { if [ -n "$handed" ]; then grep -vxF -f <(printf '%s\n' "$handed"); else cat; fi; } | paste -sd, -)"
  asks=0; [ -n "$askids" ] && asks="$(tr ',' '\n' <<<"$askids" | wc -l)"
  hv=0; [ "$host" = - ] && [ -n "$pane" ] && grep -qxF "${target%%/*}/$pane" <<<"$heavy" && hv=1
  [ -z "$qblind" ] || blind_row
  local hask hdoc
  IFS=$'\t' read -r hask hdoc < <(handoff_of "$qhand" "$item")
  if [ -n "${hask:-}" ]; then
    askids="$(tr ',' '\n' <<<"$askids" | grep -vxF "$hask" | paste -sd, -)"
    asks=0; [ -n "$askids" ] && asks="$(tr ',' '\n' <<<"$askids" | wc -l)"
    item="moved:${item#*:}"; item="${item%% *} handed off its doc ${hdoc##*/} and ask $hask"
  fi
  parkn="$(parked_of "$askids")"
}

# collect_item: the queue item's board row and starter, the session's carried asks, and a done item's merged PRs.
# It sets qrow, the row's slice of the queue (q_row), which every later per-row queue reader takes.
collect_item() {
  case "$item" in own:* | moved:* | review:*) islugs="${item#*:}"; islugs="${islugs%% *}" ;; esac
  qrow="$(q_row "$islugs")"
  case "$item" in
    own:* | moved:* | review:*)
      irel="${item%%:*}"; islug="${islugs%%,*}"
      IFS=$'\t' read -r irow iby < <(jq -rn --arg s "$islug" 'first(inputs | select(.slug == $s)
        | [(.row // (.from // "" | if startswith("board:") then sub("^board:"; "") else "" end)
            | if . == "" then "-" else . end), (.by // "-")] | @tsv)' <<<"$qrow" 2>/dev/null)
      irow="${irow:--}"; iby="${iby:--}"; carried="$(session_carried "$qrow" "$sid" "$item" "${target%%/*}:$tsess" "$islugs")"
      [[ "$item" != own:* ]] || landers="$(item_landers "$qrow" "$islugs")"
      # The canary item still running for this session, for the state doc's item.canary (the shepherd's takeover
      # closes such a row with no branch check). A sandboxed lane's item carries its `canary:` id, and dispatch scores
      # and closes that run around it, so its row is no canary of the session's to close.
      icanary="$(canary_open "$item")"
      if [ -z "$icanary" ] || jq -en --arg s "$icanary" 'first(inputs | select(.slug == $s) | has("canary"))' <<<"$qrow" >/dev/null 2>&1; then
        icanary=-
      fi ;;
  esac
  # A landed item's (outcome landed) merged PRs are the session's landed ones when its transcript names no merged PR, none
  # open and every state known. A landing train merges a member's commits through its own train/* PR and
  # closes the member, so the transcript names only the closed member while agent-land records the train
  # PR on the item (ar-1324: ucp-342 #2166 closed, train #2178 merged, 2026-11-10, read STALLED). The item
  # is this session's by item_of's join. pr: and merged: are lists in step; a merged: shorter than pr:
  # cannot say which PR lacks its merge (agent-land settle_prior), so it names none.
  if [ "$landed" = - ] && [ "$irel" = moved ] \
     && jq -e 'all(.state != null and .state != "OPEN")' <<<"$prs" >/dev/null 2>&1; then
    landed="$(jq -rn --arg s "$islug" --arg sid "$sid" --arg me "${target%%/*}:$tsess" '
      [inputs | select(.slug == $s and .outcome == "landed")
        | (.sessions // "" | split(" ") | map(select(. != ""))) as $ss
        | select(($ss | any(. == $sid)) or ($ss == [] and (.session // "") == $me))
        | (.pr // "" | split(" ") | map(select(. != ""))) as $p | (.merged // "" | split(" ") | map(select(. != ""))) as $m
        | select(($m | length) >= ($p | length)) | $p[] | "#" + sub(".*#"; "")]
      | if length == 0 then "-" else join(",") end' <<<"$qrow" 2>/dev/null)"
    landed="${landed:--}"
  fi
}

# collect_git: the clone's git facts (a worker's through its panel row), a checkout's, a handed-off item's and another session's PR dropped, and a sibling repo's PR.
collect_git() {
  # Its own PRs in the clone's repo (store own-prs): one holding HEAD is the row's PR, never another session's (ar-10315).
  if [ "$host" = - ]; then read -r g dirty ahead pr state ci inpr branch behind conflicts fork oid names < <(git_facts "$cwd" "$edited" "$sjob" "$chain" '' "$(sess_store own-prs --dir "$cwd" --prs "$prs" -- "$islugs" <<<"$qrow")")
  else
    IFS=$'\x1f' read -r wmain worigin whead < <(jq -r '.git // {} | [.main // "", .origin // "", .head // ""] | join("\u001f")' <<<"$line" 2>/dev/null)
    gd="$(worker_clone "${wmain:-}" "${worigin:-}")"; gd="${gd:--}"; whead="${whead:--}"
    read -r g dirty ahead pr state ci inpr branch behind conflicts fork oid names < <(worker_git_facts "$line" "$gd" "$sjob" "$chain" "$([ "$gd" = - ] || sess_store own-prs --dir "$gd" --prs "$prs" -- "$islugs" <<<"$qrow")")
  fi
  # What a deployed checkout off its default branch holds is one fault, its CHECKOUT row, and no
  # session's work: 2026-11-06 it read 9 files ahead on all 16 sessions there, each one STALLED.
  if [ "$host" = - ] && [ "$g" = 1 ] && in_checkout "$cwd" "$off"; then ahead=0 pr=- state=- ci=- oid=- inpr=1; fi
  # A run that handed its item off, or another run that landed it, left nothing here to land (handed_on).
  if [ "$g" = 1 ] && [ "$irel" = moved ] && [ "$dirty" = 0 ] && [ "$ahead" -gt 0 ] && [ "$pr" = - ] \
     && handed_on "$host" "$qrow" "$islug" "$cwd" "$gd" "$line"; then ahead=0; fi
  # A branch PR this session did not make is another session's (pr_not_here): drop it,
  # and the commits it holds with it. An open one stays unless a validate fail hands it back.
  if [ "$g" = 1 ] && pr_not_here "$host" "$state" "$qrow" "$islugs" "$cwd" "$pr" "$branch" "$prs" "$transcript" "$planf" \
            "$(jq -r --arg c "$cwd" --arg s "$sid" 'select(.cwd == $c and .session_id != $s and (.host // "-") == "-")
                | .plan_file // empty' <<<"$panel" 2>/dev/null)"; then
    [ "$inpr" = 1 ] && ahead=0
    pr=- state=- ci=- oid=-
  fi
  # No PR for this branch here: an open PR of its own in another repo is the row's PR. Its
  # conflict is not this clone's to measure, so it is unknown (-).
  if [ "$host" = - ] && [ "$g" = 1 ] && [ "$pr" = - ]; then
    IFS=$'\t' read -r xr xpr xci xoid < <(sibling_pr "$cwd" "$prs")
    if [ -n "${xpr:-}" ]; then pr="$xpr" state=OPEN ci="$xci" oid="$xoid" conflicts=-; else xr=-; fi
  fi
}

# collect_plan: the plan's phases and its copy under another file name.
collect_plan() {
  [ "$host" != - ] || planf="$(row_plan "$islugs" "$started" "$planf")"; IFS=$'\t' read -r pdone ptotal pnext < <(plan_phases "$planf")   # the item's own plan outranks the transcript's
  phases="$(phases_word "$planf" "$inplan" "$pdone" "$ptotal")"
  plist="$planf"
  # A copy of a queued plan under another file name is that plan (plan_copy_of): the items name it and
  # tick it, and the session may tick its own, so a phase is done when either plan says so.
  plj="$(plan_phase_list "$planf")"
  if [[ "$phases" == */* ]] && [ "$pdone" -lt "$ptotal" ]; then
    pcopy="$(plan_copy_of "$planf")"
    [ -z "$pcopy" ] || merged="$(jq -c --slurpfile b <(printf '%s\n' "$(plan_phase_list "$pcopy")") 'select(length == ($b[0] | length))
      | [to_entries[] | .value + (if .value.state == "open" then {state: $b[0][.key].state} else {} end)]' <<<"$plj")"
    if [ -n "$merged" ]; then
      plist="$pcopy" plj="$merged"
      IFS=$'\t' read -r pdone ptotal pnext < <(jq -r '[(map(select(.state != "open")) | length), length,
        (map(select(.state == "open"))[0].name // "-")] | map(tostring) | join("\t")' <<<"$plj")
      phases="$pdone/$ptotal"
    fi
  fi
}

# collect_plan_items: which open phases the queue's items hold (the pq, prun and pwq the row shows) and the landed list a phase names.
collect_plan_items() {
  # The plan's unchecked phases are queue items of their own: its next phase is not this session's.
  # An item that records `phases:` holds only those checklist numbers, so later phases queued
  # while this session works the next one do not make it queued (ar-267: agent-2 read DONE
  # mid-phase 3 because phases 4 and on were items); one with no `phases:` whose task names one
  # ("Phase 2 of", "Phase Tailnet of": a number or the phase name's first word) holds that one,
  # and one that names none holds all (ar-2368: forgejo-hetzner-tailnet's "Phase Tailnet of"
  # held all six open phases, and two shepherds told its plan's session to close).
  # An item whose task names this session (its id's first 8 characters or its target, as a whole
  # token) is a report about it, not a holder of its phases (ar-2452: the bug-report item ar-2449
  # quoted the plan's path, held P3, and close --self read "plan finished"). A misfire fails safe:
  # the phase reads as next, never as queued.
  # The plan is queued only when every open phase is held; else its first free one is next.
  # A read that fails is named unreadable, and tick logs no blink for the row (blind_row) (ar-2905).
  dsp="$(dispatch_tag "$items" "$irel" "$islugs")"
  pq="$pnext"
  # With a phase open, a merged PR is a landed phase only when the plan names it: a side item's PR
  # (2026-11-16 the chore #2118 of hub/dotfiles:1's own done item, named by no phase of its plan) is not
  # the plan's, so the row never claims it (landed_named). A closed PR keeps its list: the PR that replaced
  # it (a landing train's) is the one that closed it (ar-1324).
  if [[ "$phases" == */* ]] && [ "$pdone" -lt "$ptotal" ] && [ "$landed" != - ] && [ "$state" != CLOSED ]; then
    landed="$(landed_named "$landed" "$planf" "$plist" "$(plan_pointer "$planf" | cut -f1)")"
  fi
  if [[ "$phases" == */* ]] && [ "$pdone" -lt "$ptotal" ]; then
    local qd
    # Items match by file name: a plan symlinked to its canonical name (plan mode wrote one, the
    # phases were queued under the other) matches either.
    # A pointer stub ("Phase N of <plan>.md") reads through to that plan: its open phases are the
    # canonical plan's phase N on, and the items name the canonical file (2026-11-14).
    # A phase add --plan filed on its board row behind a gate holds it as an item does (plan_gated_rows), and a whole
    # plan filed as one row holds all its phases (plan_whole_rows, ar-5445); plan_holders_fill reads them once a run.
    pass_fill "$CACHE/plan_holders" plan_holders_fill
    local canon ptgt pbase=1 pn
    canon="$(realpath -q -- "$plist" 2>/dev/null)" || canon="$plist"
    IFS=$'\t' read -r ptgt pn < <(plan_pointer "$plist")
    [ -z "${ptgt:-}" ] || { canon="$ptgt"; pbase="$pn"; }
    qd="$(jq -rs --arg p "$planf" --arg q "${canon:-$plist}" --arg own "${dsp#*: }" --arg mine "$mine" --arg sid "${sid:0:8}" --arg tgt "$target" \
            --slurpfile open <(printf '%s\n' "$(jq -c --slurpfile b <(printf '%s\n' "$pbase") '[.[] | select(.state == "open") | {n: ((if (.n | type) == "number" then .n + $b[0] - 1 else .n end) | tostring), name: .name}]' <<<"$plj")") \
            "$PLAN_ITEMS_JQ"' def names_me: (.task // "") as $t
              | any($sid, $tgt; . as $w | $w != "" and (($t | split($w)) as $p
                  | any(range(1; $p | length); ($p[. - 1] | test("[0-9A-Za-z]$") | not) and ($p[.] | test("^[0-9A-Za-z]") | not))));
            [.[] | select(.slug != $own and (.slug as $s | $mine | split(",") | all(. != $s)) and (holds_plan($p) or holds_plan($q)) and (names_me | not))
               | {slug, st: (.state // "queued"), ph: (.phases // "" | tostring | split(" ") | map(select(. != ""))),
                  ses: (if ((.session // "") | contains(":")) then (.session | sub(":"; "/")) else null end),
                  tp: ((.task // "") | (capture("(?i)\\bphase (?<t>[^\\s:,]+) of ") | .t | ascii_downcase) // null)}] as $it
            | def holds($o): .tp as $t
                | if (.ph | length) > 0 then (.ph | index($o.n)) != null
                  elif $t == null then true
                  elif ($t | test("^[0-9]+$")) then ($t | tonumber | tostring) == $o.n
                  else ($o.name | ascii_downcase | sub("^(phase +)?[0-9]+[.:)]? *"; "")
                        | startswith($t) and (.[($t | length):] | test("^([^a-z0-9]|$)"))) end;
            [$it[] | select(. as $i | any($open[0][]; . as $o | $i | holds($o)))] as $holders
            | [$open[0][] | select(. as $o | any($it[]; holds($o)) | not)] as $free
            | [$holders[] | select(holds($open[0][0]))] as $first
            | ([$first[] | select(.ses != null) | .ses][0] // "-") as $run
            | (if ($first | length) > 0 and all($first[]; .st == "queued") then "1" else "-" end) as $wq
            | if ($holders | length) == 0 then empty
              elif ($free | length) == 0 then "queued:" + ($holders | map(.slug) | join(",")) + "\t" + $run + "\t" + $wq
              else $free[0].name + "\t" + $run + "\t" + $wq end' "$CACHE/plan_holders" 2>/dev/null)" ||
      { unreadable "plan phases of $plist"; blind_row; }
    [ -z "$qd" ] || IFS=$'\t' read -r pq prun pwq <<<"$qd"
  fi
}

# collect_main: the repo's main health, and its owner row when the session's merged PR left main red.
collect_main() {
  if [ "$g" = 1 ] && [ "$gd" != - ]; then
    IFS=$'\t' read -r mh _ < <(main_health "$gd")
    if [ "$state" = MERGED ] && [ "$mh" = RED ] && mwfs="$(main_blame "$gd" "$pr")"; then
      red="$mwfs"
      printf '%s\t%s\n' "$(repo_slug "$gd")" "$sid" >> "$CACHE/owners"
    fi
  fi
  [ "$host" != - ] || printf '%s\t%s\n' "${cwd##*/}" "$sid" >> "$CACHE/cwds"   # SHARED rows' owners, by worktree
}

# collect_activity: CI on the row's branch, at its PR head, else at HEAD.
collect_activity() {
  if [ "$g" = 1 ] && [ "$branch" != - ] && [ "$gd" != - ]; then dbase="$(default_base "$gd")"; [ "$branch" = "${dbase#*/}" ] || act_dir="$gd"; fi
  local act_sha="$oid"; [ "$oid" != - ] || act_sha="$whead"
  act="$(activity_line "${status:--}" "$ojob" "$doing" "$act_dir" "$branch" "$act_sha" "$now")"
}

# collect_wait: what an open PR waits on, and the landing queue's wait and depth.
collect_wait() {
  { IFS= read -r land_wait; IFS= read -r wait_on; } < <(pr_wait "$g" "$state" "$xr" "$gd" "$ci" "$pr" "$oid" "$chain" "$qrow" "$islugs" "$mh")
  if { [ "$host" = - ] || [ -n "$wwait" ]; } && { [ "$ojob" = queue ] || [ -n "$land_wait" ]; }; then IFS=$'\t' read -r qwait qrepo qpr qdir < <(queue_wait_of "$cwd" "$cpid" "$gd" "$wwait"); fi
  # The depth and slot are those of the repo the gate lands in (qrepo, set only when it is not the checkout's own).
  if [ -n "$FLEET_QUEUE_LABEL" ] && { [ "$ojob" = queue ] || [ -n "$land_wait" ]; } \
     && { [ "$qrepo" != - ] || { [ "$g" = 1 ] && [ "$gd" != - ]; }; }; then
    IFS=$'\t' read -r qdepth qslot < <(landing_of "$gd" "$qrepo")
  fi
  wait_on="$(train_lapse "$wait_on" "$land_wait" "$host" "$qwait" "$ojob" "$gd")"
}

# collect_bucket: the wake facts, the bucket and its finished flag, a stopped session and the blockers.
collect_bucket() {
  if [ "$host" = - ] && { [ "$idle" -ge "$FLEET_IDLE_MIN" ] || [ "$sid" = "${CLOSE_SELF:-}" ]; }; then
    IFS=$'\t' read -r wake cron < <(wake_facts "$transcript" "$started" "$now" "$idle" "$phases" "$pdone" "$ptotal" "$pq")
  fi
  bucket="$(session_bucket "$status" "$plan" "$asks" "$hv" "$bidle" "$g" "$dirty" "$ahead" \
            "$pr" "$state" "$ci" "$inpr" "$red" "$phases" "$pq" "$conflicts" "$ojob" "$names" "$landed" "$bitem" "$wait_on" "$cron" - "$carried" "${detached:+${wake/#-/$detached}}" "$landers")"
  # Every ask it waits on is parked: the human's later step, still NEEDS, never STALLED (ar-7872). The reason
  # keeps "pending ask", so the close flow and ask_wait read it as an ask; "parked" keeps the shepherd's nudge off.
  if [ "$asks" -gt 0 ] && [ "${parkn:-0}" -ge "$asks" ]; then
    bucket="${bucket/" pending ask(s)"/" pending ask(s) parked for the human's later step"}"
  fi
  fin=0; session_finished "$status" "$plan" "$asks" "$hv" "$bidle" "$g" "$dirty" "$ahead" \
           "$pr" "$state" "$ci" "$inpr" "$red" "$phases" "$pq" "$conflicts" "$ojob" "$names" "$landed" "$bitem" "$wait_on" - - - - "$landers" && fin=1
  # An idle session whose transcript ends on its own stop line is stopped (stopped_bucket); a finished one is left to DONE.
  # A worker's transcript is on the worker: its row carries how it ended (wend, wp_row), and stopped_bucket reads only that.
  if [ "$status" = idle ] && [ "$hv" = 0 ] && [ "$ojob" != agent ] && [ "$fin" = 0 ] \
     && [ "$idle" -ge "$FLEET_API_ERROR_IDLE_MIN" ]; then
    if [ "$host" = - ]; then IFS=$'\t' read -r stopped stopat < <(stopped_bucket "$transcript" "$bucket" "$red")
    else IFS=$'\t' read -r stopped stopat < <(stopped_bucket - "$bucket" "$red" "$wend"); fi
    [ -z "$stopped" ] || bucket="$stopped"
  fi
  blk="$(work_blockers "$askids" "$status" "$plan" "$asks" "$hv" "$bidle" "$g" "$dirty" "$ahead" \
           "$pr" "$state" "$ci" "$inpr" "$red" "$phases" "$pq" "$conflicts" "$ojob" "$names" "$landed" "$bitem" "$wait_on" - "$(merged_prs "$prs")" - - "$landers")"
  [ "$host" != - ] || elsewhere="$(edited_work_blockers "$cwd" "$edited" "$sid")"
  if [ -n "$elsewhere" ]; then
    fin=0
    blk="${blk:+$blk; }${elsewhere#* }"
    case "${bucket%% *}" in
      DONE | LANDED | CHAT) bucket="$elsewhere" ;;
    esac
  fi
  if [[ "$blk$bucket" == *"is still open with every phase done or queued"* ]]; then
    blk="$(item_failed_text "$bitem" "$qrow" "$blk"$'\x1f'"$bucket")"
    blk="$(watch_wait_text "$bitem" "$blk")"; bucket="${blk#*$'\x1f'}"; blk="${blk%%$'\x1f'*}"
  fi
}

# item_closed_pr <queue lines: q_row> <slug> -> the comma list of the running item's recorded PRs (`open_pr:` or `pr:`,
# "<repo>#<n>") when the PR store lists every one and each is CLOSED; else nothing. A store that cannot answer or
# does not list a recorded PR yet, or a PR replaced by a merged one the item also records (a landing train's), names none.
item_closed_pr() {
  local refs repo rows=""
  refs="$(jq -r --arg s "$2" 'select(.state == "running" and (.slug // "") == $s)
      | ((.open_pr // "") + " " + (.pr // "" | tostring)) | split(" ")[] | select(test("^[^#]+#[0-9]+$"))' <<<"$1" 2>/dev/null | sort -u)"
  [ -n "$refs" ] || return 0
  while IFS= read -r repo; do
    rows+="$(repo_prs "$repo" | jq -c --arg r "$repo" '.[] | {ref: "\($r)#\(.number)", state}' 2>/dev/null)"$'\n'
  done < <(sed 's/#[0-9]*$//' <<<"$refs" | sort -u)
  jq -rn --arg refs "$refs" '($refs | split("\n")) as $want | [inputs | select(.ref as $x | $want | index($x))]
    | if (map(.ref) | unique | length) == ($want | length) and all(.state == "CLOSED") then map(.ref) | unique | join(",") else empty end' <<<"$rows" 2>/dev/null
}

# item_failed_text <item_of answer> <queue lines: q_row> <reason text> -> the text with each own item held open with
# every phase done or queued whose recorded PR closed unmerged (item_closed_pr) named as failed: its land never
# happened, so the close verdict (CLOSE_JQ only-item) must not hand it to close_items_sample to move done ok, and the
# row reads STALLED on the fail (ar-8417: dotfiles-agent-49's ask-ktwlyo-2026-12-08-answered-take-all, PR #5233).
item_failed_text() {
  local s pr held own="${1#own:}" text="$3"
  [[ "$1" == own:* ]] || own=
  for s in ${own//,/ }; do
    held="its item $s is still open with every phase done or queued"
    [[ "$text" == *"$held"* ]] || continue
    pr="$(item_closed_pr "$2" "$s")"
    [ -n "$pr" ] || continue
    text="${text//"$held"/"its item $s failed: its PR $pr closed without merging"}"
  done
  printf '%s' "$text"
}

# watch_wait_text <item_of answer> <reason text> -> the text with each own item held open with every phase done or
# queued that is a red item for a Sentinel watch (json_watch) whose close the watch holds (watch_close_held) named as
# waiting on that watch: agent-land and agent-queue move done both refuse to close it ok while the watch trips
# (watch-item.sh), so the close verdict (CLOSE_JQ only-item) and the shepherd's nudge say to park it in review, where
# reap closes it once the watch reads OK (ar-7901: ar-4554 was told twice to move done). collect_bucket runs it once
# on the blockers and the bucket joined by a unit separator, so each item's watch is looked up once. Only an item that records its PR: reap settles a review item by its PR (reap_close_ok),
# and leaves one without in review.
watch_wait_text() {
  local s w held own="${1#own:}" text="$2"
  [[ "$1" == own:* ]] || own=
  for s in ${own//,/ }; do
    held="its item $s is still open with every phase done or queued"
    [[ "$text" == *"$held"* ]] || continue
    w="$(json_watch "$(q_items "$s" | jq -nc 'first(inputs | select(.state == "running" and (.pr // "") != ""))' 2>/dev/null)")"
    [ -n "$w" ] && watch_close_held "$w" || continue
    text="${text//"$held"/"its item $s waits until watch $w reads OK, every phase done or queued"}"
  done
  printf '%s' "$text"
}

# collect_fact: the fact a nudge is keyed on, and whether this one was nudged or escalated.
collect_fact() {
  # A sibling repo's PR is named the way GitHub cross-references it, so the nudge says where it is.
  [ "$xr" = - ] || { bucket="${bucket//PR #$pr/PR $xr#$pr}"; blk="${blk//PR #$pr/PR $xr#$pr}"; }
  # An open PR's fact carries its head commit, so a push that is still red is a new fact
  # and gets a new nudge, while the same commit is never nudged twice. A conflict's fact
  # carries the merge base instead: a push that leaves it unresolved is the same fact, and
  # only a branch that took the base in (was clean) and conflicts again is a new one.
  # Carrying on is activity, not a fact: a session flipping between busy and idle must never page twice.
  fact="${bucket%, carrying on}"; [ "$pr" != - ] && fact="$fact @$branch"
  # One error is one fact (its minute), so a second one after a nudge restarted the session is nudged again.
  [ -z "$stopat" ] || fact="$fact at $stopat"
  if [ "$bucket" = "STALLED PR #$pr conflicts with the default branch" ]; then
    fact="$fact base ${fork:0:12}"
  elif [ "$state" = OPEN ] && [ "$oid" != - ]; then fact="$fact@${oid:0:12}"; fi
  nudged "$sid" "$fact" && n=1; escalated "$sid" "$fact" && e=1
  [ ! -e "$CLOSED/$sid" ] || n=1
}

# wait_project <gate dir> <session cwd> [<gate repo>] -> the project the session's queue gate lands in when it is not the
# session's own, else "-": the project of <gate repo> (queue_wait_of's, an owner/repo other than the checkout's), else
# of the worktree the gate runs in. A landing: line names the project the wait is in, so a unity-core-playground PR
# gated from a dotfiles window reads as a unity-core-playground wait (ar-9013), and so does one a unity-core session
# lands by `agent-land <N> --repo` from its own worktree (ar-10111).
wait_project() {
  local gp="" own
  [ "${3:--}" = - ] || gp="$(project_lookup "$3" 2>/dev/null)" || gp=""
  [ -n "$gp" ] || [ "$1" = - ] || gp="$(resolve_project_name "$1" 2>/dev/null)"
  [ -n "$gp" ] || { echo -; return 0; }
  own="$(resolve_project_name "$2" 2>/dev/null)"
  if [ -n "$gp" ] && [ "$gp" != _unscoped ] && [ "$gp" != "$own" ]; then echo "$gp"; else echo -; fi
}

# item_priority <slug|-> -> the queue priority of item <slug> (its newest line in the pass's one queue read, q_index), or
# "-" when the read has no such item: the critical line offers the bump only to an item not already urgent (ar-10113).
item_priority() {
  local i last=""
  [ "${1:--}" = - ] || for i in ${qidx[$1]-}; do last="$i"; done
  if [ -n "$last" ]; then jq -r '.priority // "-"' <<<"${qline[last]}" 2>/dev/null || echo -; else echo -; fi
}

# collect_emit: print the row's tab-separated record. A row with a critical path (critical_of) also carries the priority
# of the item its bump would raise: the PR body's Item: slug (pr_item), else the session's own.
collect_emit() {
  local crit pit cpri=-
  crit="$(critical_of "$land_wait" "$irow" "$gd" "$pr")"; pit="$(pr_item "$gd" "$pr")"
  if [ "${crit%%$'\t'*}" != - ]; then
    if [ "$pit" != - ]; then cpri="$(item_priority "$pit")"; else cpri="$(item_priority "${islugs%%,*}")"; fi
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t-\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "${bucket%% *}" "$target" "$sid" \
    "$cwd" "$branch" "$pr" "$idle" "$ctx" "$planf" "$n" "${bucket#* }" "${pane:--}" "$e" "${dsp:--}" \
    "$pdone" "$ptotal" "$pnext" "$fin" "$behind" "$conflicts" "$state" "$ci" "$dirty" "$ahead" \
    "$(labels_of "$sid")" "${status:--}" "$age" "$asks" "$fact" "${blk:--}" \
    "$prs" "$(prs_cell <<<"$prs")" "$work" "$jobs" "$human" "$parked" "$compactions" "$topic" "$doing" "$said" "$gate" "$test" "$mh" \
    "$plj" "${acct:--}" "$islugs" "$irel" "$irow" "$iby" "$(resolve_project_name "$cwd")" "$host" "${act:--}" "$ownask" "$inplan" "$cwin" "${ojob:--}" "$qwait" "$qdepth" "$prun" "$pwq" "$wake" "$crit" "${shown:-0}" "${mman:-0}" "$(quiet_before "$restored" "$host" "${target%%/*}/$pane" "$since")" "$qrepo" "$qpr" "${mdl:--}" "${harn:--}" "${parkn:-0}" "${icanary:--}" "$pit" "$(wait_project "$qdir" "$cwd" "$qrepo")" "$cpri" "${qslot:--}"
}

# plan_gated_fill: the board's gated phases and whole-plan rows (plan_gated_rows, plan_whole_rows), for plan_holders_fill.
plan_gated_fill() { local bf; bf="$(board_feed)"; plan_gated_rows "$bf"; plan_whole_rows "$bf"; }

# plan_holders_fill: the live items ($qjson), gated board rows (plan_gated_fill) and in-flight done items
# (inflight_done) that can hold a phase of any plan (holds_any_plan), under pass_fill, so each row's phase read
# scans about a third of the queue (ar-8333). A line jq cannot read leaves one no row's read parses: each row is
# named unreadable and blind, as when every row read the whole queue.
plan_holders_fill() {
  { printf '%s\n' "$qjson"; plan_gated_fill; inflight_done; } \
    | jq -c "$PLAN_ITEMS_JQ"' select(holds_any_plan)' 2>/dev/null || echo unreadable
}

# collect_shards: build the rows of the numbered lines on stdin ("<n>\t<agent-panel line>") in FLEET_ROW_SHARDS
# shards at once, and print them in line order. Each shard takes the next line under a lock as it frees up, so
# a slow row holds one shard, and writes each row to its own file, read back in order once all are done.
# Why: FLEET_ROW_SHARDS. The pass caches the rows share fill once under pass_fill.
collect_shards() {
  local k n=1 rows="$CACHE/rows.d"
  if [[ "$FLEET_ROW_SHARDS" =~ ^[1-9][0-9]*$ ]]; then n=$FLEET_ROW_SHARDS
  else echo "fleet-sessions: FLEET_ROW_SHARDS=$FLEET_ROW_SHARDS is not a count; building rows one at a time" >&2; fi
  mkdir -p "$rows"
  # The shards read the pipe on fd 7 and /dev/null on fd 0, so no command of a row can take a line from it.
  for (( k = 1; k <= n; k++ )); do collect_shard ".$k" "$rows" 7<&0 < /dev/null & done
  wait
  cat "$rows"/* 2>/dev/null   # zero-padded names: the glob's order is the line order
}

# collect_shard <suffix> <dir>: one shard of collect_shards. ROW_SHARD names its blind_row mark.
collect_shard() {
  local ROW_SHARD="$1" num line
  while { flock 8; IFS=$'\t' read -r -u 7 num line; } 8>"$CACHE/.rows.lock"; do
    collect_row > "$2/.$num"   # moved into place whole: a shard that dies mid-row (set -u) leaves no half row for the glob
    mv -f "$2/.$num" "$2/$num"
  done
}

# collect_row: the row of one agent-panel line, <line> (collect_shard's local), read by dynamic scope as are collect's.
collect_row() {
  # close --self reads one row: the others' git, gh and transcript reads cost a minute (54 rows).
  [ -z "${CLOSE_SELF:-}" ] || [[ "$line" == *"$CLOSE_SELF"* ]] || return 0
  rm -f "$CACHE/blind_row${ROW_SHARD:-}"
  local target pane status plan sid cwd since ctx planf tsess idle bidle asks ownask hv bucket fact edited \
        pdone ptotal pnext phases fin started age oid askids blk transcript prs \
        work jobs human parked compactions topic doing said gate test ojob acct mdl harn pq names landed live cpid host cwin shown mman dlive detached wwait wend
  prof fields collect_fields
  prof waits collect_waits
  local solo item parkn=0
  prof asks collect_asks
  # The row's queue item (item_of's one join), with the board row it came from and who started it (`by`);
  # islugs keeps every item running here (own:a,b), the JSON's item.also.
  local islug=- islugs=- irel=- irow=- iby=- carried=- landers=- icanary=-
  prof item collect_item
  local sjob=- chain="$(chain_hold "$qrow" "$islugs" "$irel")"; { [ "$status" = shell ] || [ -n "$dlive" ]; } && sjob="$ojob"
  # gd is the clone repo-wide reads go through: the cwd here, this machine's clone of a worker's repo
  # (worker_clone), - when there is none. whead is a worker's HEAD, for activity_line.
  local gd="$cwd" whead=- wmain worigin
  local xr=- xpr xci xoid
  prof git collect_git
  local plist pcopy="" plj merged=""
  prof plan collect_plan
  local dsp=- n=0 e=0 prun=- pwq=- mine="$(own_slugs "$item")"
  prof plan_items collect_plan_items
  # mh is this repo's main health for the row's main_red (RED, OK, UNKNOWN; - outside git).
  local red=- mh=- mwfs
  prof main collect_main
  # ACTIVITY: CI is read on a branch off the default one, at its PR head, else at HEAD.
  local act act_dir=- dbase
  prof activity collect_activity
  # What an open PR waits on (pr_wait), and the item the bucket reads (handed_item); only a landing-slot wait carries the slot's wait, depth and critical path.
  local wait_on="" land_wait="" bitem; bitem="$(handed_item "$item" "$irel" "$state" "$qrow" "$gd" "$xr" "$pr" "$dirty" "$inpr" "$ojob" "$sid" "${target%%/*}:$tsess" "$irow")"
  # A session waiting its landing turn carries how long its gate has waited and how deep its repo's
  # landing queue is, so the shepherd names a multi-hour wait on its own line (ar-2525).
  local qwait=- qdepth=- qslot=- qrepo=- qpr=- qdir=-
  prof wait collect_wait
  # The transcript can be 40 MB, so it is read only for an idle session, or the one asking about itself (wake_facts).
  local cron=- wake=-
  local stopped="" stopat=""
  local elsewhere=""
  prof bucket collect_bucket
  prof fact collect_fact
  prof emit collect_emit
  [ ! -f "$CACHE/blind_row${ROW_SHARD:-}" ] || echo "$sid" >> "$CACHE/blind"
}

collect() {
  local now heavy
  # The one `project` every row carries is the name the hooks give its directory; a pass that cannot
  # load it fails here, not as a row with no project.
  # shellcheck source=/dev/null
  . "$SESSIONS_BIN/../../.config/shared-hooks/project-name.sh" || return 1
  now="$(date +%s)"
  heavy="$(heavy_panes)"; so_canon_init "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" 2>/dev/null || :
  local panel items qjson qrow qitems off qheld qhand PENDING_ASKS restored qlive="" qblind=
  local -a qline=() qvalid=()
  local -A qidx=()
  prof sources collect_sources
  # rows times collect_shards from its start, so its wall counts the wait on parked and remote upstream; its CPU is the row builds'.
  PENDING_ASKS="$(pending_asks)" || { unreadable agent-ask; echo "*" >> "$CACHE/blind"; }
  { [ -n "$panel" ] && printf '%s\n' "$panel"; prof parked parked_lines "$panel"; prof remote remote_panel_lines; } \
    | awk 'length($0) { printf "%08d\t%s\n", NR, $0; fflush() }' | prof rows collect_shards
  [ -z "${CLOSE_SELF:-}" ] || return 0
  prof main_rows main_rows
  prof checkout_rows checkout_rows "$off"
  prof shared_rows shared_rows
}

# nightly_item_owners -> "<repo slug>\t<session>" per running nightly-green-* or nightly-fix-* item
# (the owner and fix items of fix-ci, "A red on main"), its repo its project's checkout
# (project_repo_path), its session the Claude session it last ran in, else its tmux session. An item
# with no session recorded owns nothing; one whose session is gone is moved off running by
# `fleet-dispatch reap`, which each timed dispatch pass runs. Why: 2026-11-15 unity-core-playground read owners [] while two
# nightly-fix items ran, so a covered red read as the human's (ar-2467).
nightly_item_owners() {
  local proj who dir slug
  while IFS=$'\t' read -r proj who; do
    dir="$(project_repo_path "$proj")"
    [ -n "$dir" ] && [ -n "$who" ] && slug="$(repo_slug "$dir")" || continue
    printf '%s\t%s\n' "$slug" "$who"
  done < <(jq -r 'select(.state == "running" and (.slug // "" | test("^nightly-(green|fix)-")))
      | [.project // "", (((.sessions // "") | split(" ") | map(select(. != "")) | last) // .session // "")]
      | @tsv' <<<"${qjson:-}" 2>/dev/null)
}

# A repo's PR-only workflow that fails to start on every PR (pr_stuck, health.rs) is a second NIGHTLY row, id prstuck-<repo slug>,
# due at once and ownerless: it is no base red, so no session's row reads it as main_red (ar-9632).
# One NIGHTLY row per red repo seen this pass. Its ledger id is main-<repo slug>, so the shepherd
# escalates a nightly red once per fact; owners are the live sessions whose merge is a suspect, nudged
# on their own STALLED rows, and the sessions running a nightly item for that repo (nightly_item_owners).
# Its nudged and escalated cells read that ledger, as every row's do. A red a later run may already have
# cleared waits for that run until main_health's settle epoch, its wait_until (ar-7198).
# A repo whose run ledger is down for a cause every repo shares (main_health's `ledger`: a GitHub rate
# limit, no sync pass) has no row of its own (its sessions' rows keep their last cells, branch_runs'
# blind_row): the pass has one row instead, id main-run-ledger, naming the cause, a rate limit's
# reset, and the repos it hides. Its fact leaves the repos out, so a repo joining is not a new fact. Its wait_until is the
# reset plus FLEET_LEDGER_GRACE_MIN, before which the shepherd has nothing due for it (a limit clears
# itself); past that, or with no reset known, it is due as an ownerless NIGHTLY row is (ar-230: on
# 2026-10-26 13:32 one rate limit was a CI unreadable row per repo, each one a high page).
main_rows() {
  local f slug st wfs sha repo kind settle sid reason owners down="" cause reset until=- pw pi pn
  nightly_item_owners >> "$CACHE/owners"
  sort -o "$CACHE/owners" "$CACHE/owners"   # row shards append as each row finishes: sorted, a tick's owners keep their order
  for f in "$CACHE"/main_*; do
    [ -f "$f" ] || continue
    kind="" settle=-
    IFS=$'\t' read -r st wfs sha repo kind < "$f"
    slug="${f##*/main_}"; sid="main-$slug"
    case "$st" in
      RED) reason="$repo red: $wfs" settle="${kind:--}" ;;
      UNKNOWN) if [ "$kind" = ledger ]; then down="${down:+$down, }$repo"; continue; fi
               reason="$repo main CI unreadable (the run ledger has no fresh sync of it)" ;;
      *) continue ;;
    esac
    owners="$(awk -F'\t' -v s="$slug" '$1 == s && !seen[$2]++ { print $2 }' "$CACHE/owners" 2>/dev/null | paste -sd, -)"
    nightly_row "$repo" "$sid" "$reason" "NIGHTLY $reason" "${owners:--}" "$settle"
  done
  for f in "$CACHE"/prstuck_*; do
    [ -s "$f" ] || continue
    slug="${f##*/prstuck_}"
    IFS=$'\t' read -r pw pi pn repo < "$f"
    reason="$repo PR-only workflow fails to start on PRs: $(awk -F'\t' '{ printf "%s%s (%s branches, newest run %s)", (NR > 1 ? ", " : ""), $1, $3, $2 }' "$f")"
    nightly_row "$repo" "prstuck-$slug" "$reason" "NIGHTLY $reason" - -
  done
  [ -n "$down" ] || return 0
  cause="$(sed -n '1s/^ledger down: //p' "$CACHE/ledger_down" 2>/dev/null)"
  if [[ "$cause" =~ ^(.*),\ resets\ ([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z)$ ]] && reset="$(date -d "${BASH_REMATCH[2]}" +%s 2>/dev/null)"; then
    cause="${BASH_REMATCH[1]}, resets $(date -d "@$reset" +%H:%M)"
    until=$((reset + FLEET_LEDGER_GRACE_MIN * 60))
  fi
  reason="CI run ledger unreadable: ${cause:-no cause given}"
  nightly_row "run ledger" main-run-ledger "$reason (main CI of $down waits on it)" "NIGHTLY $reason" - "$until"
}

# nightly_row <repo> <sid> <reason> <fact> <owners> <wait_until epoch or -> -> one NIGHTLY row, its nudged
# and escalated cells read from the shepherd ledger for <fact>. A failed queue read lost the item owners:
# the row keeps its last cells (keep_blind).
nightly_row() {
  local nu=0 e=0
  [ -z "${qblind:-}" ] || echo "$2" >> "$CACHE/blind"
  nudged "$2" "$4" && nu=1; escalated "$2" "$4" && e=1
  # column 43, a session's main_red, is a NIGHTLY row's wait_until (json_rows)
  printf 'NIGHTLY\t%s\t%s\t-\t-\t-\t0\t0\t-\t%s\t%s\t-\t%s\t%s\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\t%s\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0\t%s\n' "$1" "$2" "$nu" "$3" "$e" "$5" "$4" "$6"
}

# checkout_rows <checkouts, one per line>: one CHECKOUT row each. The reflog says where to and when,
# the post-checkout hook's record for this HEAD says who. The row is born escalated: Sentinel's
# main-checkout-branch watch is the one page, and it trips from an inline probe that needs nothing
# from the tree this fault may have replaced. Its fact is the HEAD, so a further move is a new one.
checkout_rows() {
  local d name head short base at gs where actor reason
  while IFS= read -r d; do
    [ -n "$d" ] || continue
    name="${d##*/}" head="$(git -C "$d" rev-parse HEAD)" base="$(default_base "$d")"
    short="${head:0:12}" at= gs=
    IFS=$'\t' read -r at gs < <(git -C "$d" log -g -1 --date=unix --format='%gd%x09%gs' --grep-reflog='^checkout: moving' 2>/dev/null)
    where="$(git -C "$d" symbolic-ref -q --short HEAD)"
    [ -n "$where" ] || where="${gs##* to }"
    at="${at//[^0-9]/}"
    actor="$(awk -F'\t' -v h="$head" '$3 == h { a = $4 } END { print a }' "$LEDGER/checkout-moves.tsv" 2>/dev/null)"
    reason="$name checkout on ${where:-$short} since $(date -d "@$at" '+%a %H:%M' 2>/dev/null || echo unknown), moved by ${actor:-an unrecorded actor}: stowed scripts run it, git -C $d switch ${base#*/}"
    printf 'CHECKOUT\t%s\tcheckout-%s\t-\t-\t-\t0\t0\t-\t0\t%s\t-\t1\t-\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\tCHECKOUT %s @%s\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0\n' "$name" "$name" "$reason" "$name" "$short"
  done <<<"$1"
}

# One SHARED row per test that failed on FLEET_SHARED_RED_BRANCHES branches (a detached checkout
# counts by its worktree) within the last FLEET_SHARED_RED_MIN minutes of $TEST_FAILURES and
# $POOL_FAILURES, a branch red on both counted once. No session
# owns it: fleet-shepherd check finds or files the owner, an item or a quarantine row (shared_sample), the pass tells
# the owners once (nudged), and only a red no item could be filed for escalates (ar-185, ar-623).
# Its fact is the episode's first failure, an episode ending at a quiet gap longer than the window, so one more branch is not a new page and the
# same test red again tomorrow is. Owners are the live sessions in the failing worktrees.
# A ledger line may carry a fifth column, the failure's fingerprint (a baseline-count test's count
# delta, say), - or none when unknown: a branch counts by its latest one, and a test is shared only
# when one fingerprint, with the unknown ones, reaches the bar. A different delta on each branch is
# each branch's own diff, not a shared cause (ar-2448: FlakePatternTests on agent-4 and agent-23).
# A test FLEET_SHARED_RED_OWN names fails by design on each branch's own change, so it makes no row (ar-7454).
shared_rows() {
  local ledgers=() f test start n keys owners sid reason fact nu e win="${FLEET_SHARED_RED_MIN}m"
  for f in "$TEST_FAILURES" "$POOL_FAILURES"; do [ -f "$f" ] && ledgers+=("$f"); done
  [ "${#ledgers[@]}" -gt 0 ] && [ -n "$(find "${ledgers[@]}" -mmin -"$FLEET_SHARED_RED_MIN" 2>/dev/null)" ] || return 0   # nothing new in the window
  [ $(( FLEET_SHARED_RED_MIN % 60 )) = 0 ] && win="$(( FLEET_SHARED_RED_MIN / 60 ))h"
  : >> "$CACHE/cwds"
  sort -o "$CACHE/cwds" "$CACHE/cwds"   # row shards append as each row finishes: sorted, a tick's owners keep their order
  sort -t$'\t' -k1,1n "${ledgers[@]}" | awk -F'\t' -v OFS='\t' -v now="$(date +%s)" -v cw="$CACHE/cwds" \
      -v w="$(( FLEET_SHARED_RED_MIN * 60 ))" -v min="$FLEET_SHARED_RED_BRANCHES" '
    FILENAME == cw { sids[$1] = sids[$1] " " $2; next }
    $1 !~ /^[0-9]+$/ || $1 > now || $4 == "" { next }
    {
      t = $4; k = ($3 == "-" || $3 == "") ? $2 : $3
      if (!(t in last) || $1 - last[t] > w) start[t] = $1
      last[t] = $1
      if ($1 < now - w) next
      if (!((t, k) in seen)) { seen[t, k] = 1; b[t, ++nb[t]] = k }
      if (!((t, k, $2) in wt)) { wt[t, k, $2] = 1; wts[t, k] = wts[t, k] " " $2 }
      fp[t, k] = ($5 == "-") ? "" : $5
    }
    END {
      for (x in fp) if (fp[x] != "") { split(x, p, SUBSEP); if (++c[p[1], fp[x]] > mx[p[1]]) { mx[p[1]] = c[p[1], fp[x]]; g[p[1]] = fp[x] } }
      # the branches of the largest fingerprint, with the unknown ones, in first-failure order
      for (t in nb) {
        n = 0; keys = ""; o = ""; delete own; delete wd
        for (j = 1; j <= nb[t]; j++) {
          k = b[t, j]
          if (fp[t, k] != "" && fp[t, k] != g[t]) continue
          n++; keys = keys (n > 1 ? ", " : "") k
          m = split(wts[t, k], ws, " ")
          for (i = 1; i <= m; i++) {
            if (ws[i] in wd) continue
            wd[ws[i]] = 1; q = split(sids[ws[i]], s, " ")
            for (r = 1; r <= q; r++) if (!(s[r] in own)) { own[s[r]] = 1; o = o (o == "" ? "" : ",") s[r] }
          }
        }
        if (n >= min) print t, start[t], n, keys, (o == "" ? "-" : o)
      }
    }' "$CACHE/cwds" - | sort |
  while IFS=$'\t' read -r test start n keys owners; do
    [ -z "$FLEET_SHARED_RED_OWN" ] || ! [[ "$test" =~ $FLEET_SHARED_RED_OWN ]] || continue
    sid="shared-$(printf '%s' "$test" | tr -c 'A-Za-z0-9' _)"
    reason="$test red on $n branches in $win: $keys"
    fact="SHARED $test @$start"
    nu=0; nudged "$sid" "$fact" && nu=1; e=0; escalated "$sid" "$fact" && e=1
    printf 'SHARED\t%s\t%s\t-\t-\t-\t0\t0\t-\t%s\t%s\t-\t%s\t%s\t-\t-\t-\t-\t0\t-\t-\t-\t-\t-\t-\t-\t-\t-\t0\t%s\t-\t[]\t-\t0\t0\t0\t0\t0\t-\t-\t-\t0\t0\n' "$test" "$sid" "$nu" "$reason" "$e" "$owners" "$fact"
  done
}

# gate_log_idle <host|-> <status, or detached for an idle session whose gate runs detached> <open job> <cwd> <idle min>
# [<transcript>] [<worker wait>] -> the idle minutes the bucket reads. For a session whose shell (or detached process) is a gate or test, the
# minutes since the newest write to a FLEET_GATE_LOGS file under the worktree or to an open background task's output file
# (open_outputs), gate_log_min, when under <idle min>; otherwise <idle min>. A worker's row reads its <worker wait>'s
# log_min, read there (wp_wait), and no output file: its transcript is on the worker. A local
# suite.sh gate prints into Logs/gate.txt while the transcript sees nothing (2026-11-04 agent-23 read "background
# shell idle over 120m" with ~80 classes done), and a gate in the landing-slot wait prints a line a minute
# (2026-11-10 agent-92's gate-and-land.sh, 2h behind #2103, read STALLED CI red, ar-1334). The mtime is the event; a
# gate that ended leaves a log whose age only grows. A local shell that is no gate or test (job jobs or none) counts the
# write to any open task's output file the same way (open_tasks, ar-9004); a worker's row has no output file to read.
# idle_min and the wake and close reads keep the transcript's own idle.
gate_log_idle() {
  local idle="$5" age root logs="$FLEET_GATE_LOGS"
  local -a outs=()
  if [ "$1" = - ] && [ "$2" = shell ] && { [ "$3" = jobs ] || [ "$3" = none ]; }; then
    # No gate or test: only an open task's own output file counts (not the worktree's gate logs), and only a row already idle
    # past FLEET_IDLE_MIN is worth the transcript scan. The file's mtime is trusted, as a gate's is (ar-9004, 2026-12-11
    # hp-victus dotfiles-agent-30: a paced purge printing as it went read STALLED).
    [ -n "${6:-}" ] && [ "$idle" -ge "$FLEET_IDLE_MIN" ] || { echo "$idle"; return; }
    mapfile -t outs < <(open_tasks "$6" | cut -f2)
    logs=""
  else
    { [ "$1" = - ] || [ -n "${7:-}" ]; } && { [ "$2" = shell ] || [ "$2" = detached ]; } && { [ "$3" = gate ] || [ "$3" = test ]; } || { echo "$idle"; return; }
    [ "$1" != - ] || [ -z "${6:-}" ] || mapfile -t outs < <(open_outputs "$6")
  fi
  if [ "$1" = - ]; then
    # The worktree root, so a session started in a subdirectory finds the same log; no glob expands.
    root="$(git -C "$4" rev-parse --show-toplevel 2>/dev/null)" || root="$4"
    age="$(FLEET_GATE_LOGS="$logs" gate_log_min "$root" "${outs[@]}")"
  else
    age="$(jq -r '.log_min // empty' <<<"$7" 2>/dev/null)"
  fi
  [[ "$age" =~ ^[0-9]+$ ]] && [ "$age" -lt "$idle" ] && idle="$age"
  echo "$idle"
}

# detached_gate <host|-> <status> <idle min> <open job> <cwd> <claude pid> <target> <panel rows> [<worker wait>] -> gate,
# test or queue (live_wait) when an idle session past FLEET_IDLE_MIN runs one detached, else nothing. A gate started with &
# outlives the Bash call that started it: the call returns, Claude reads idle, and ci-gate.sh still runs in the worktree,
# so the shell probes never ran and the row read STALLED (unity-core-playground-agent-3, run 42525454189, ar-1085). The
# detached process is reparented away from the claude, so only its cwd ties it to the session: a checkout that another
# live row (<panel rows>, by cwd) shares, or $HOME, names nobody's gate (checkout_alone). A worker's row reads both from
# its <worker wait> (wp_wait), which its worker read against its own rows; with none it reads nothing.
detached_gate() {
  local kind
  [ "$2" = idle ] && [ "$3" -ge "$FLEET_IDLE_MIN" ] && [ "$4" != agent ] && [ "$4" != human ] || return 0
  if [ "$1" = - ]; then checkout_alone "$5" "$7" "$8" || return 0
  else [ "$(jq -r '.alone // false' <<<"${9:-}" 2>/dev/null)" = true ] || return 0; fi
  kind="$(live_wait "$5" "$6" "${9:-}")"
  case "$kind" in gate | test | queue) echo "$kind" ;; esac
}

# queue_gate_of <cwd> [<claude pid>] [<worker wait>] -> "<minutes>\t<repo>\t<pr>\t<dir>" of the oldest FLEET_QUEUE_GATES process live_wait
# would find, or nothing. <minutes> is how long the session has waited its landing turn (ar-2525: 2026-11-15
# unity-core-playground-agent-3's gate-and-land.sh sat 3.5h behind #2733 with #2726 green); one `ps` of the matched
# pids, and a pid gone since the snapshot reads nothing. collect asks for a session whose open job is queue and for
# one whose PR is held by the landing queue or a train, since a gate-and-land behind another PR's re-check can read
# as another open job (ar-3486: agent-27 #2900 behind #2539 read overdue). <repo> is the owner/repo that gate lands in
# (agent-land's own order: --repo, the item's recorded pr:, its cwd's origin) and <pr> the number `agent-land <N>`
# names, each "-" when the command line or checkout does not say. <dir> is the oldest gate's own working directory (the
# worktree it runs in, which names the project the wait is in); "-" for a worker's process, which gives its age from
# <worker wait> and no checkout here.
# Why: a lander the session runs from another repo's worktree (2026-11-21 lab/dotfiles-agent-24: a gate-line.py --land
# on unity-core-playground #2492) waits on that repo's PR, and the landing line read the session's own, `dotfiles PR
# #2492` (ar-4303).
queue_gate_of() {
  local pid cmd pids="" age top="" old="" repo="" pr=- dir=
  local -A cmds=()
  while IFS=$'\t' read -r pid cmd; do
    [ -z "$pid" ] || { pids+="${pids:+,}$pid"; cmds[$pid]="$cmd"; }
  done < <(sess_store queue-procs --gates "$FLEET_QUEUE_GATES" --wait "${3:-}" <<<"$(proc_lines "$@")")
  [ -n "$pids" ] || return 0
  while read -r age pid; do
    [[ "$age" =~ ^[0-9]+$ ]] || continue
    if [ -z "$top" ] || [ "$age" -gt "$top" ]; then top="$age" old="$pid"; fi
  done < <(if [ -n "${3:-}" ]; then
              jq -r --arg p ",$pids," '.procs[]? | (.[0] | tostring) as $id | select($p | contains("," + $id + ",")) | "\(.[1]) \(.[0])"' <<<"$3" 2>/dev/null
            else ps -o etimes=,pid= -p "$pids" 2>/dev/null; fi)
  [ -n "$top" ] || return 0
  cmd="${cmds[$old]:-}"
  # A worker's pid names another machine's process: its cwd is not this one's.
  [ -n "${3:-}" ] || dir="$(readlink "/proc/$old/cwd" 2>/dev/null)" || dir=
  # agent-land <pr>'s number: its first bare integer before --plan and --phase (their text holds numbers), past any --flag value.
  if [[ "$cmd" =~ agent-land[[:space:]](.*) ]]; then
    local -a w; read -ra w <<<"${BASH_REMATCH[1]}"
    local i=0
    while [ "$i" -lt "${#w[@]}" ]; do
      case "${w[$i]}" in
        --plan | --phase) break ;;
        --repo | --item) i=$((i + 2)) ;;
        --*) i=$((i + 1)) ;;
        *) [[ "${w[$i]}" =~ ^[0-9]+$ ]] && pr="${w[$i]}"; break ;;
      esac
    done
  fi
  # The repo agent-land lands in: --repo, else the repo of the item's own pr:<owner>/<repo>#<pr>, else its checkout's origin.
  if [[ "$cmd" =~ (^|[[:space:]])--repo[[:space:]]([^[:space:]]+) ]]; then repo="${BASH_REMATCH[2]}"
  else
    if [ "$pr" != - ] && [[ "$cmd" =~ (^|[[:space:]])--item[[:space:]]([^[:space:]]+) ]]; then
      repo="$(jq -r --arg s "${BASH_REMATCH[2]}" --arg n "$pr" 'first(select(.slug == $s) | (.pr // "" | tostring | split(" ")[]) | select(endswith("#" + $n)) | sub("#.*"; ""))' \
        < <(q_items "${BASH_REMATCH[2]}") 2>/dev/null)"
    fi
    if [ -z "$repo" ]; then
      repo=-
      if [ -n "$dir" ]; then repo="$(origin_repo "$dir" 2>/dev/null)" || repo=-; fi
    fi
  fi
  [ -n "$repo" ] || repo=-
  printf '%s\t%s\t%s\t%s\n' $(( top / 60 )) "$repo" "$pr" "${dir:--}"
}

# queue_wait_of <cwd> <claude pid> <git dir or -> [<worker wait>] -> "<minutes>\t<repo>\t<pr>\t<dir>" of queue_gate_of, each "-" when unknown, the repo
# "-" too when it is the row's own (<git dir>'s origin, compared case-insensitively): only a lander run from another
# repo's worktree names its repo (ar-4303). <dir> is the gate's working directory, always given: collect names its project.
queue_wait_of() {
  local w r p d own=-
  IFS=$'\t' read -r w r p d < <(queue_gate_of "$1" "$2" "${4:-}")
  [ "$3" = - ] || own="$(origin_repo "$3" 2>/dev/null)" || own=-
  [ "${r,,}" != "${own,,}" ] || r=-
  printf '%s\t%s\t%s\t%s\n' "${w:--}" "${r:--}" "${p:--}" "${d:--}"
}

# api_error_stop <transcript> [<end line>]: "<code>\t<timestamp to the minute>" when the transcript's last message
# is Claude Code's own `API Error: <code>` line (claude_end: a provider end; a limit notice
# with no code is the limit watch's), else nothing. The
# CLI retries first, so that line means the turn is over and only a message restarts it. 2026-11-13
# 01:46-01:51 PST a transient Cloudflare 403 stopped 10 sessions at an idle prompt; each read WORKING
# until it tripped overdue, and three never moved without a nudge. Only the tail is read (a first
# line cut by tail is skipped): a later message, a nudge or the human's, makes the error not last. A worker's row
# gives claude_end's line as <end line>, read where its transcript is; that line is then the only source.
api_error_stop() {
  local why code at
  if [ -n "${2:-}" ]; then IFS=$'\t' read -r why code at <<<"$2" || true
  else IFS=$'\t' read -r why code at < <(claude_end "${1:-}") || true; fi
  [ "${why:-}" != provider ] || printf '%s\t%s\n' "$code" "$at"
}

# stopped_bucket <transcript|-> <bucket> <main red|-> [<worker end line>] -> "<bucket>\t<stop minute>" when an idle session's transcript ends on
# its own stop line, else nothing: nothing in such a session wakes without a message. An API Error (api_error_stop) replaces
# a WORKING row (idle under FLEET_IDLE_MIN, a pending CI run) and a STALLED, LANDED or UNCLEAR one that reads "clean, nothing
# on the branch": a stop with no work to show is the stop's own fact (ar-8599). A resume that killed a background gate or test
# (resume_killed_gate) replaces a WORKING or STALLED one, since rerunning it is the next step whatever the tree reads, but
# not a nightly-red suspect, a PR conflict or a red CI run, whose own nudge comes first (ar-1902 review).
stopped_bucket() {
  local s k at
  case "$2" in
    WORKING* | STALLED*"clean, nothing on the branch"* | LANDED*"clean, nothing on the branch"* | UNCLEAR*"clean, nothing on the branch"*)
      s="$(api_error_stop "$1" "${4:-}")"
      [ -z "$s" ] || { printf 'STALLED turn ended on API Error %s\n' "$s"; return 0; } ;;
  esac
  case "$2" in
    WORKING*) ;;
    "STALLED PR #"*" conflicts with the default branch" | "STALLED PR #"*" CI red") return 0 ;;
    STALLED*) [ "$3" = - ] || return 0 ;;
    *) return 0 ;;
  esac
  [ "$1" != - ] || return 0 # a worker's row carries only the API Error stop; its transcript is not here
  IFS=$'\t' read -r k at < <(resume_killed_gate "$1")
  [ -z "${k:-}" ] || printf 'STALLED resume killed its background %s (%s) before it finished\t%s\n' "${k%% *}" "${k#* }" "$at"
}

# plan_keys_read -> "<phase key> TAB <plan file>" for each plan a queue item of this pass names, for plan_copy_of.
plan_keys_read() {
  local f
  jq -r '.plan // empty' "$CACHE/qall" 2>/dev/null | sort -u | while IFS= read -r f; do
    printf '%s\t%s\n' "$(plan_phase_key "$f" | tr '\n' '\037')" "$f"   # a keyless plan still names its file for the check below
  done
}

# plan_copy_of <plan file> -> the one plan a queue item of this pass names ($CACHE/qall) that this plan is a
# copy of under another file name, its phase names the same (plan_phase_key), or nothing. Plan mode
# names a plan at random, and a planner chat that queues its phases often writes them to a named plan
# first, so the items name that one: 2026-11-14 hub/dotfiles:9, :10 and :13 read LANDED with a next
# phase while every phase was a queue item of the named plan, and were told to queue them again. A plan
# an item names itself (by file name), or one whose phases match two named plans, is its own.
plan_copy_of() {
  local keys="$CACHE/plan_keys" own b="${1##*/}"
  pass_fill "$keys" plan_keys_read
  awk -F'\t' -v b="$b" '{ n = split($2, p, "/"); if (p[n] == b) { found = 1; exit } } END { exit !found }' "$keys" && return 0
  own="$(plan_phase_key "$1" | tr '\n' '\037')"
  [ -n "$own" ] || return 0
  K="$own" awk -F'\t' '$1 == ENVIRON["K"] { n++; f = $2 } END { if (n == 1) print f }' "$keys"   # ENVIRON: -v would read a backslash in a name
}

# --- bash facts ---------------------------------------------------------------------------
# The fact reads that run outside programs (git, so_session_prs, the worker panels) or keep per-pass state in the shell.

# store_landed <toplevel> -> exit 0 when <toplevel> is the root of the agent store or the notes vault, which
# store-sync lands on its own (#2719, ar-3883).
store_landed() {
  [ -n "$1" ] || return 1
  store_tops
  [[ "$STORE_TOPS" == *":$1:"* ]]
}

# store_tops: read the stores' roots (":<root>:<root>:") into STORE_TOPS once. collect calls it before its row
# loop, since store_landed runs inside each row's subshells, where a value it set would be lost with the subshell.
store_tops() { [ -z "$STORE_TOPS" ] || return 0; STORE_TOPS="$(sess_store store-tops -- "$AGENT_STORE" "$NOTES_STORE")"; }

# edited_work_blockers <cwd> <edited paths>: unlanded work in other repositories this
# session edited. Never scan unrelated sibling worktrees or count their work as ours, nor a
# store store-sync lands (store_landed), nor a submodule pointer there it did not move (foreign_pin).
edited_work_blockers() {
  local cwd="$1" edited="$2" top path dir g dirty ahead pr state ci inpr branch behind conflicts fork oid names why bucket red health workflows kind=WORKING out=""
  [ -n "$edited" ] || return 0
  top="$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null)"
  while IFS= read -r dir; do
    [ -n "$dir" ] && [ "$dir" != "$top" ] && ! store_landed "$dir" || continue
    read -r g dirty ahead pr state ci inpr branch behind conflicts fork oid names < <(git_facts "$dir" "$edited" - "" 1)
    red=-
    if [ "$state" = MERGED ]; then
      IFS=$'\t' read -r health _ < <(main_health "$dir")
      if [ "$health" = RED ] && workflows="$(main_blame "$dir" "$pr")"; then
        red="$workflows"
        [ -z "${3:-}" ] || printf '%s\t%s\n' "$(repo_slug "$dir")" "$3" >> "$CACHE/owners"
      fi
    fi
    # A completed checklist suppresses plan blockers: only this tree's git facts matter.
    why="$(work_blockers '' idle 0 0 0 30 "$g" "$dirty" "$ahead" "$pr" "$state" "$ci" "$inpr" "$red" 1/1 - "$conflicts" - "$names")"
    if [ -n "$why" ]; then
      bucket="$(session_bucket idle 0 0 0 "$FLEET_IDLE_MIN" "$g" "$dirty" "$ahead" "$pr" "$state" "$ci" "$inpr" "$red" 1/1 - "$conflicts" - "$names")"
      [ "${bucket%% *}" != STALLED ] || kind=STALLED
      out="${out:+$out; }$dir: $why"
    fi
  done < <(
    while IFS= read -r path; do
      [[ "$path" = /* ]] || continue
      dir="$(dirname -- "$path")"
      while [ ! -d "$dir" ] && [ "$dir" != / ]; do dir="$(dirname -- "$dir")"; done
      git -C "$dir" rev-parse --show-toplevel 2>/dev/null
    done <<<"$edited" | sort -u
  )
  [ -z "$out" ] || printf '%s unlanded work in %s' "$kind" "$out"
}

# in_checkout <dir> <checkouts, one per line>: <dir> is one of them or inside one.
in_checkout() {
  local c
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    case "$1/" in "$c"/*) return 0 ;; esac
  done <<<"$2"
  return 1
}

remote_panel_lines() {
  local name out rc why all='' quiet=() d="$CACHE/remote.d" i
  local -a names=() pids=()
  fleet_hosts >/dev/null
  mkdir -p "$d"
  # Every worker is read at once, each read timed as remote@<host>, and its rows printed in roster order as
  # its read ends: a slow or hung worker costs its own read, never the sum (two at the 45 s guard were 90 s
  # of a 120 s tick, ar-8456).
  while IFS= read -r name; do
    names+=("$name")
    prof "remote@$name" fleet_host_panel "$name" > "$d/${#names[@]}" &
    pids+=("$!")
  done < <(fleet_peers)
  for i in "${!names[@]}"; do
    name="${names[i]}"
    # Exit 3 is a read with a gap (agent-panel README): keep its rows, and name it so tick does
    # not log the sessions it missed as gone.
    rc=0; wait "${pids[i]}" || rc=$?
    out="$(< "$d/$((i + 1))")"
    [ "$rc" -eq 3 ] && { unreadable "agent-panel@$name"; echo + >> "$CACHE/blind"; }
    [ "$rc" -eq 0 ] || quiet+=("$name")
    if [ "$rc" -ne 0 ] && [ "$rc" -ne 3 ]; then
      # ssh exits 255 when the host does not answer; 124 is fleet_host_panel's timeout; any other code is agent-panel's own failure.
      why="did not answer"; [ "$rc" -eq 255 ] || why="ran agent-panel, which exited $rc"; [ "$rc" -ne 124 ] || why="ran past ${_FH_PANEL_SECS}s"
      jq -cn --arg h "$name" --arg w "$why" '{host: $h, why: $w}' >> "$CACHE/silent"
      continue
    fi
    [ -z "$out" ] || { printf '%s\n' "$out"; all+="$out"$'\n'; }
  done
  printf '%s' "$all" | fleet_panel_publish "$FLEET_PANEL_TTL" "${quiet[@]}" ||
    echo "fleet-sessions: could not publish $(fleet_panel_file); readers ask the workers instead" >&2
  return 0
}

# session_prs <transcript> -> the PRs this session opened or merged, as a JSON array of {repo, number, state,
# merged_at}; a PR its repo's list does not reach has a null state. A Forgejo alias host is read as the store's
# (so_canon_claims; collect runs so_canon_init once). The join: own_prs.rs session_prs.
session_prs() {
  local f="$1" prs
  [ -f "$f" ] || { echo '[]'; return; }
  prs="$(so_session_prs "$f" | so_canon_claims "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" 2>/dev/null | jq -c '.prs // []')" \
    || { unreadable "PR claims (project map or alias list)"; blind_row; echo '[]'; return; }
  [ -n "$prs" ] || { echo '[]'; return; }
  pass_store session-prs <<<"$prs"   # a pipe, never argv: a PR list outgrows an argument's 128 KB
}
