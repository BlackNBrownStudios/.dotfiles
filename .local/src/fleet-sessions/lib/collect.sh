# shellcheck shell=bash
# fleet-sessions lib/collect.sh: The full pass that builds one row per session (collect and the collect_* helpers it calls row by row), plus the main, nightly, checkout and shared rows.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").


# collect_sources: read the queue and the panel into collect's locals (items panel off qblind, and q_index's), by dynamic scope.
# The queue is read once, into $CACHE/qall, and indexed (q_index) for the rows' slices (q_row); the PR store's checks too (prs_prefetch).
# The pass inputs of a row's asks (row-asks, row.rs AskPass) go to $CACHE once: qlive qhand qheld qitems panel.
collect_sources() {
  PROC_SNAP="$CACHE/procs"   # the first process read of the pass writes /proc into it (probes.rs Snap)
  store_tops
  off="$(off_default_checkouts)"
  # A week of done items too: a session whose item finished, was requeued or moved to another
  # session has to see that, or it reads as never started (ar-343).
  # A failed read (agent-queue exits 1 with nothing when its lock stays busy past LOCK_WAIT) is not
  # "no items": every row reads its item through row-asks, so each row is blind (ar-2839).
  agent-queue list --json --state all --since "$(date -d "$FLEET_ITEM_DAYS days ago" +%F)" > "$CACHE/qall" 2>/dev/null \
  || { unreadable agent-queue; qblind=1; }
  q_index "$CACHE/qall"
  prs_prefetch
  jq -c 'select(.state != "done")' "$CACHE/qall" > "$CACHE/qlive" 2>/dev/null || :
  # The few items of a doc+ask kind that filed their report and ask (items.rs handoff_of): read once, not per row.
  : > "$CACHE/qhand"
  [ ! -r "$KINDS" ] || jq -c --slurpfile k "$KINDS" '
  select((.type // "") as $t | $t != "" and $k[0][$t].exit == "doc+ask" and (.report // "") != "" and (.ask // "") != "")' "$CACHE/qall" > "$CACHE/qhand" 2>/dev/null
  # The asks a live item holds through its ask:<id>[=<option>] tag, "<ask id>\t<the item's sessions>". That item
  # carries the ask on, so it is no longer an open question of the session it took it from, whatever state the
  # item reaches before the answer (ar-764); facts.rs handed_asks says which sessions those are.
  jq -r '(.sessions // "") as $s | (.tags // "") | splits("\\s+")
  | select(startswith("ask:")) | .[4:] | sub("=.*"; "") | "\(.)\t\($s)"' "$CACHE/qlive" > "$CACHE/qheld" 2>/dev/null
  # "<state>\t<session>\t<sessions>\t<slug>\t<finished epoch>\t<pr>\t<outcome: agent-queue stamps it on every close>\t<host>" per item, for item_of.
  jq -r '[.state, (.session // "" | if . == "" then "-" else . end),
    (.sessions // "" | if . == "" then "-" else . end), .slug,
    (.finished // "" | fromdateiso8601? // 0),
    (.pr // "" | tostring | sub(".*#"; "") | if . == "" then "-" else . end),
    (.outcome // "" | if . == "" then "-" else . end),
    (.host // "" | if . == "" then "-" else . end)] | map(tostring) | @tsv' "$CACHE/qall" > "$CACHE/qitems" 2>/dev/null
  # "<slug>\t<project>: <slug>" for each item dispatch started in a tmux session: the [dispatch:] tag.
  items="$(jq -r '
  select(.state != "queued" and ((.session // "") | contains(":")))
  | "\(.slug)\t\(.project): \(.slug[:60])"' "$CACHE/qlive" 2>/dev/null)"
  # A pass that could not read a source says so in $CACHE/unreadable, and marks the rows it feeds
  # in $CACHE/blind (keep_blind), so tick never logs a blink (a session "gone", a PR "-") as a change.
  # The local agent-panel feeds every row, parked ones included (parked_lines reads it): a failure
  # that printed nothing is "*"; exit 3 with rows is a gap, "+", like a remote one.
  # Exit 3 (a read with a gap) still prints the rows it read; they are kept, and the pass is named.
  # Every harness (claude, codex, opencode, agy) is a row, busy or idle by agent-panel's one activity reading,
  # its session id as session_id, so item_of (row.rs) joins it by sessions: like a Claude. No harness branch here.
  local prc=0
  panel="$("${AGENT_PANEL:-agent-panel}" list --json 2>/dev/null)" || prc=$?
  if [ "$prc" -ne 0 ]; then
  unreadable agent-panel
  if [ "$prc" -eq 3 ] && [ -n "$panel" ]; then echo + >> "$CACHE/blind"; else echo '*' >> "$CACHE/blind"; fi
  fi
  printf '%s\n' "$panel" > "$CACHE/panel"
  # The panes fleet-dispatch restore reopened, "<server>/<pane id> <epoch>" each: row-tail reads them (quiet_before).
  sess_store restored-panes <<<"$panel" > "$CACHE/restored"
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

# collect_waits: the plan approval and open job (row-waits, row.rs row_waits, where the rules and their whys live), an
# idle session's detached gate and the idle minutes its gate's logs reset (probes.rs detached_gate, gate_log_idle), the
# session's PRs, its idle minutes. The op reads the row's processes itself, from the pass's /proc snapshot.
collect_waits() {
  idle=$(( (now - since) / 60 ))
  IFS=$'\x1f' read -r plan inplan ojob dlive bidle < <(sess_store row-waits --gates "$FLEET_QUEUE_GATES" --conf "$FLEET_TIME_USE_CONF" \
    --close-self "${CLOSE_SELF:-}" --wait "$wwait" --snap "${PROC_SNAP:-}" --panel "$CACHE/panel" --idle-min "$FLEET_IDLE_MIN" \
    --logs "$FLEET_GATE_LOGS" -- "$plan" "$status" "$doing" "$host" "$sid" "$ojob" "$transcript" "$cwd" "$cpid" "$idle" "$target")
  prs="$(session_prs "$transcript")"
  tsess="${target#*/}"; tsess="${tsess%:*}"
  age=-; [[ "$started" =~ ^[0-9]+$ ]] && age=$(( (now - started) / 60 ))
}

# collect_asks: the session's queue item, its own asks, and a handed-off doc ask (row-asks, row.rs row_asks); item is
# the caller's local.
collect_asks() {
  IFS=$'\x1f' read -r item ownask askids asks hv parkn < <(sess_store row-asks --cache "$CACHE" --asks "$ASK_ROOT" \
    --host "${FLEET_HOST:-}" -- "$target" "$pane" "$host" "$sid" "${target%%/*}:$tsess" "$started")
  [ -z "$qblind" ] || blind_row
}

# collect_item: the queue item's board row and starter, the session's carried asks, its landers and canary, the
# landed PRs and where a moved item went (row-item, row.rs row_item). It sets qrow, the row's slice of the queue (q_row), which every later per-row
# queue reader takes.
collect_item() {
  case "$item" in own:* | moved:* | review:*) islugs="${item#*:}"; islugs="${islugs%% *}" ;; esac
  qrow="$(q_row "$islugs")"
  IFS=$'\x1f' read -r irel islug irow iby carried landers icanary landed iat < <(pass_store row-item --canary "${CANARY_SLUG_RE:-}" \
    --prs <(printf '%s\n' "$prs") "$item" "$islugs" "$sid" "${target%%/*}:$tsess" <<<"$qrow")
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
  # and the commits it holds with it. An open one stays unless a validate fail hands it back. One a
  # validate item here reviews keeps all but its conflict: merging the base in would move the head
  # it reviews, and resolving it is the author's code (agent-land fail_holds).
  [ "$g" = 1 ] && case "$(pr_not_here "$host" "$state" "$qrow" "$islugs" "$cwd" "$pr" "$branch" "$prs" "$transcript" "$planf" \
            "$(jq -r --arg c "$cwd" --arg s "$sid" 'select(.cwd == $c and .session_id != $s and (.host // "-") == "-")
                | .plan_file // empty' <<<"$panel" 2>/dev/null)")" in
  pr) [ "$inpr" = 1 ] && ahead=0; pr=- state=- ci=- oid=- ;;
  conflict) conflicts=- ;;
  esac
  # No PR for this branch here: an open PR of its own in another repo is the row's PR. Its
  # conflict is not this clone's to measure, so it is unknown (-).
  if [ "$host" = - ] && [ "$g" = 1 ] && [ "$pr" = - ]; then
    IFS=$'\t' read -r xr xpr xci xoid < <(sibling_pr "$cwd" "$prs")
    if [ -n "${xpr:-}" ]; then pr="$xpr" state=OPEN ci="$xci" oid="$xoid" conflicts=-; else xr=-; fi
  fi
}

# collect_plan: the plan's phases and its copy under another file name (items.rs plan_facts, where the rule and its why live).
collect_plan() {
  IFS=$'\037' read -r planf pdone ptotal pnext phases plist plj \
    < <(sess_store plan-facts --store "$PLANS_STORE" --cache "$CACHE" -- "$host" "$islugs" "$started" "$planf" "$inplan")
}

# collect_plan_items: which open phases the queue's items hold (the pq, prun and pwq the row shows; plan_items.rs,
# where the rule and its whys live) and the landed list a phase names.
collect_plan_items() {
  dsp="$(dispatch_tag "$items" "$irel" "$islugs")"
  pq="$pnext"
  [[ "$phases" == */* ]] && [ "$pdone" -lt "$ptotal" ] || return 0
  # With a phase open, a merged PR is a landed phase only when the plan names it: a side item's PR
  # (2026-11-16 the chore #2118 of hub/dotfiles:1's own done item, named by no phase of its plan) is not
  # the plan's, so the row never claims it (landed_named). A closed PR keeps its list: the PR that replaced
  # it (a landing train's) is the one that closed it (ar-1324).
  if [ "$landed" != - ] && [ "$state" != CLOSED ]; then
    landed="$(landed_named "$landed" "$planf" "$plist" "$(plan_pointer "$planf" | cut -f1)")"
  fi
  local qd
  qd="$(pass_store plan-items "$planf" "$plist" "${dsp#*: }" "$mine" "${sid:0:8}" "$target" <<<"$plj")"
  [ -z "$qd" ] || IFS=$'\t' read -r pq prun pwq <<<"$qd"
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
  if { [ "$host" = - ] || [ -n "$wwait" ]; } && { [ "$ojob" = queue ] || [ -n "$land_wait" ]; }; then
    IFS=$'\t' read -r qwait qrepo qpr qdir < <(sess_store queue-wait --gates "$FLEET_QUEUE_GATES" --snap "${PROC_SNAP:-}" \
      --queue "$CACHE/qall" --wait "$wwait" -- "$cwd" "$cpid" "$gd")
  fi
  # The depth and slot are those of the repo the gate lands in (qrepo, set only when it is not the checkout's own).
  if [ -n "$FLEET_QUEUE_LABEL" ] && { [ "$ojob" = queue ] || [ -n "$land_wait" ]; } \
     && { [ "$qrepo" != - ] || { [ "$g" = 1 ] && [ "$gd" != - ]; }; }; then
    IFS=$'\t' read -r qdepth qslot < <(landing_of "$gd" "$qrepo")
  fi
  wait_on="$(train_lapse "$wait_on" "$land_wait" "$host" "$qwait" "$ojob" "$gd")"
}

# collect_tail: the row's bucket, fact and record (row-tail, the fleet crate's src/sessions/tail/, where each rule and
# its why live), from the row locals tail_cells names and its queue lines. The project names are this shell's registry's.
collect_tail() {
  local v w=()
  for v in "${tail_cells[@]}"; do w+=("$v=${!v-}"); done
  AGENT_QUEUE_PROJECT_MAP="$(project_map_file)" WT_ROOT="$(wt_root)" health_store row-tail \
    --bucket-idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" --ended "$ENDED_REASON" \
    --canary "${CANARY_SLUG_RE:-}" --conf "$FLEET_TIME_USE_CONF" --api-idle-min "$FLEET_API_ERROR_IDLE_MIN" \
    --finished "$BUCKET_FINISHED" --dirty-names "$FLEET_DIRTY_NAMES" --tops "$STORE_TOPS" --ledger "$LEDGER" --closed "$CLOSED" --nudges "$NUDGES" \
    --labels "$LABELS" --state "$STATE_FILE" "${w[@]}" <<<"$qrow"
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
  local target pane status plan sid cwd since ctx planf tsess idle bidle asks ownask hv edited \
        pdone ptotal pnext phases started age oid askids transcript prs \
        work jobs human parked compactions topic doing said gate test ojob acct mdl harn pq names landed cpid host cwin shown mman dlive wwait wend
  prof fields collect_fields
  prof waits collect_waits
  local item parkn=0
  prof asks collect_asks
  # The row's queue item (row-asks' item_of join), with the board row it came from and who started it (`by`);
  # islugs keeps every item running here (own:a,b), the JSON's item.also.
  local islug=- islugs=- irel=- irow=- iby=- carried=- landers=- icanary=- iat=-
  prof item collect_item
  local sjob=- chain="$(chain_hold "$qrow" "$islugs" "$irel")"; { [ "$status" = shell ] || [ -n "$dlive" ]; } && sjob="$ojob"
  # gd is the clone repo-wide reads go through: the cwd here, this machine's clone of a worker's repo
  # (worker_clone), - when there is none. whead is a worker's HEAD, for activity_line.
  local gd="$cwd" whead=- wmain worigin
  local xr=- xpr xci xoid
  prof git collect_git
  local plist plj
  prof plan collect_plan
  local dsp=- prun=- pwq=- mine="$(own_slugs "$item")"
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
  prof tail collect_tail
  [ ! -f "$CACHE/blind_row${ROW_SHARD:-}" ] || echo "$sid" >> "$CACHE/blind"
}

collect() {
  local now
  # The one `project` every row carries is the name the hooks give its directory; a pass that cannot
  # load it fails here, not as a row with no project.
  # shellcheck source=/dev/null
  . "$SESSIONS_BIN/../../.config/shared-hooks/project-name.sh" || return 1
  now="$(date +%s)"
  local panel items qrow off qlive="" qblind=
  local -a tail_cells=()
  local -a qline=() qvalid=()
  local -A qidx=()
  prof sources collect_sources
  read -ra tail_cells < <(sess_store tail-cells)
  # rows times collect_shards from its start, so its wall counts the wait on parked and remote upstream; its CPU is the row builds'.
  heavy_panes > "$CACHE/heavy"
  pending_asks > "$CACHE/pending" || { unreadable agent-ask; echo "*" >> "$CACHE/blind"; }
  { [ -n "$panel" ] && printf '%s\n' "$panel"; prof parked parked_lines "$panel"; prof remote remote_panel_lines; } \
    | awk 'length($0) { printf "%08d\t%s\n", NR, $0; fflush() }' | prof rows collect_shards
  [ -z "${CLOSE_SELF:-}" ] || return 0
  prof main_rows main_rows
  prof checkout_rows checkout_rows "$off"
  prof shared_rows shared_rows
}

# main_rows: the pass's NIGHTLY rows, one per repo whose main read RED or UNKNOWN, one per repo with a PR-only
# workflow no PR can start, and one for a run ledger down for every repo; owners are the sessions whose merge
# is a suspect and those running a nightly item for the repo. Each rule and its why: the fleet crate's
# src/sessions/rows.rs (ar-151, ar-230, ar-2467, ar-7198, ar-9632, ar-10615). A failed queue read (qblind)
# lost the item owners, so each row keeps its last cells.
main_rows() { ledger_store main-rows "$CACHE" "$FLEET_LEDGER_GRACE_MIN" "${qblind:-0}"; }

# checkout_rows <checkouts, one per line>: one CHECKOUT row each, born escalated, its fact the HEAD; shared_rows: one
# SHARED row per test red on FLEET_SHARED_RED_BRANCHES branches within FLEET_SHARED_RED_MIN minutes of $TEST_FAILURES
# and $POOL_FAILURES, owned by the live sessions in the failing worktrees ($CACHE/cwds), none for a test
# FLEET_SHARED_RED_OWN names. Each rule and its why: the fleet crate's src/sessions/rows.rs (ar-185, ar-623, ar-2448, ar-7454).
checkout_rows() { ledger_store checkout-rows "$CACHE" "$MAIN_CACHE" "$FLEET_BASE_TTL" <<<"$1"; }
shared_rows() { ledger_store shared-rows "$CACHE" "$FLEET_SHARED_RED_MIN" "$FLEET_SHARED_RED_BRANCHES" "$FLEET_SHARED_RED_OWN" "$TEST_FAILURES" "$POOL_FAILURES"; }

# --- bash facts ---------------------------------------------------------------------------
# The fact reads that run outside programs (git, the worker panels) or keep per-pass state in the shell.

# store_tops: read the stores' roots (":<root>:<root>:") into STORE_TOPS once. collect calls it before its row
# loop, since edited_work_blockers runs inside each row's subshells, where a value it set would be lost with the subshell.
store_tops() { [ -z "$STORE_TOPS" ] || return 0; STORE_TOPS="$(sess_store store-tops -- "$AGENT_STORE" "$NOTES_STORE")"; }

# in_checkout <dir> <checkouts, one per line>: <dir> is one of them or inside one.
in_checkout() {
  local c
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    case "$1/" in "$c"/*) return 0 ;; esac
  done <<<"$2"
  return 1
}

# The walk is the store's (cli/remote_cmd.rs): every worker is read at once through fleet-host-panel, each
# read timed as remote@<host> and its rows printed in roster order as its read ends, so a slow or hung worker
# costs its own read, never the sum (two at the 45 s guard were 90 s of a 120 s tick, ar-8456). It reads the
# roster this shell holds (fleet_hosts), and the settings are shell variables, so the call carries them.
remote_panel_lines() {
  fleet_hosts >/dev/null
  FLEET_HOSTS_JSON="${FLEET_HOSTS_JSON-}" FLEET_HOST="$FLEET_HOST" FLEET_HOSTS_GROUP="$FLEET_HOSTS_GROUP" \
    FLEET_FETCH_SECS="$FLEET_FETCH_SECS" FLEET_SSH_TIMEOUT="$FLEET_SSH_TIMEOUT" FLEET_GATE_LOGS="${FLEET_GATE_LOGS-}" \
    sess_store remote-panel -- "$CACHE" "$FLEET_PANEL_TTL" "$_FH_PANEL_SECS"
}

# session_prs <transcript> -> the PRs this session opened or merged, as a JSON array of {repo, number, state,
# merged_at}; a PR its repo's list does not reach has a null state. The claims are agent-core's transcript prs,
# a Forgejo alias host is read as the store's, and the join is made, all in the session-prs store op.
session_prs() { pass_store session-prs "$1"; }
