# shellcheck shell=bash
# fleet-dispatch lib/row-facts.sh: Reads the facts of each board row (stage, kind, tier, worker, size, sprint, priority, gates, signatures, scope and holds) and emits the eligible rows (candidates, covered).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# A row's rank is priority.sh's prio_text_rank_set (PRIO): a bare row is the row grammar's default, as the queue gets it.

# row_fact <field> <text> [cleanup] -- one pure fact of one row (walk.rs has the fields); it fails when the store does,
# so item_tier never reads a failed call as no tier. A walk reads its rows' facts in the store (candidates.rs).
row_fact() { local r; r=$(printf '%s' "-$ROW_US$2$ROW_US$ROW_US$ROW_US${3:-1}$ROW_US$ROW_RS" | dispatch_store walk-facts --lane agent) && cut -d "$ROW_US" -f "$1" <<<"$r"; }

# row_holds_load <project> [<text>] -- what holds each row text on stdin (one a line), or the one given, from one
# `store row-holds` call (P215): T3_OF by the text's body past `- [ ] ` ("tags US full", t3_skip_into) and
# CLEANUP_OF by "project TAB text" on a DISPATCH_CLEANUP_PROJECTS project (cleanup_row_set). The store parses a
# row's kind (`notes row parse`, one call) when a skip or the cleanup verdict reads it, into ROW_KIND; a kind
# ROW_KIND holds goes in, not parsed again. A call that fails or answers short says so and holds each row a pass:
# T3_OF names the failure. A walk reads its own holds in the store (candidates.rs).
row_holds_load() {
  local text kind tags full cl p=$1 ck='' i recs=''
  local -a texts=() out=() fa=()
  if [ $# -gt 1 ]; then texts=("$2"); else
    while IFS= read -r text; do [ -z "$text" ] || texts+=("$text"); done
  fi
  [ ${#texts[@]} -gt 0 ] || return 0
  [ -z "$p" ] || [[ " $DISPATCH_CLEANUP_PROJECTS " != *" $p "* ]] || { ck=1; fa+=(--kinds "$DISPATCH_KINDS"); }
  for i in "${!texts[@]}"; do recs+="${ROW_KIND[${texts[$i]}]-?}$ROW_US${texts[$i]}$ROW_RS"; done
  # $(...) drops the store's closing newline, which mapfile would read as one more record
  recs=$(printf '%s' "$recs" | dispatch_store row-holds --skip "$DISPATCH_T3_SKIP" \
    --skip-words "${DISPATCH_T3_SKIP_WORDS:-}" --cleanup-not "${DISPATCH_CLEANUP_NOT:-}" "${fa[@]}")
  mapfile -d "$ROW_RS" -t out < <(printf '%s' "$recs")
  [ ${#out[@]} -eq ${#texts[@]} ] || { cl='store row-holds failed'; say "$cl or answered short, so its board's rows wait a pass"
    out=(); for i in "${!texts[@]}"; do out+=("?$ROW_US$cl$ROW_US$cl${ROW_US}1"); done; }
  for i in "${!texts[@]}"; do
    IFS=$ROW_US read -r kind tags full cl <<<"${out[$i]}"
    text=${texts[$i]}
    [ "$kind" = '?' ] || ROW_KIND[$text]=$kind
    T3_OF[${text#- \[ \] }]=$tags$ROW_US$full
    [ -z "$ck" ] || CLEANUP_OF[$p$'\t'$text]=$cl
  done
}

# kind_off <kind> -> why the registry keeps a row of that kind from dispatching, nothing when it may: the kind is
# off. The project's stage is dispatchable's to read, once.
kind_off() {
  [ -n "$1" ] && [ -n "${KIND_ON[$1]+x}" ] || return 0
  [ "${KIND_ON[$1]}" = true ] || echo "kind $1 is off"
}

# cleanup_row <project> <row text> -> 0 when the row cleans up an AI system: its project is in
# DISPATCH_CLEANUP_PROJECTS and its kind is cleanup in kinds.json (its `cleanup`: true, or a pattern
# the body matches too) and the body names no shared infrastructure (DISPATCH_CLEANUP_NOT), else 1.
# RANK_JQ's `cleanup`; the one source is `store row-holds` (CLEANUP_OF, row_holds_load). cleanup_row_set sets CLEANUP.
cleanup_row_set() {
  local k=$1$'\t'$2
  [[ " $DISPATCH_CLEANUP_PROJECTS " != *" $1 "* ]] || [ -n "${CLEANUP_OF[$k]+x}" ] || row_holds_load "$1" "$2"
  CLEANUP=${CLEANUP_OF[$k]:-1}
}

cleanup_row() { cleanup_row_set "$@"; echo "$CLEANUP"; }

# t3_skip_into <var> <row text> [tags] -> <var> (the caller's local): what puts the row on the human-merge
# list, empty when nothing does.
# DISPATCH_T3_SKIP is matched against its kind (`kind/<kind>`) and each of its tags (`#needs/human-merge`) one by
# one, never its words: title words held about 60 rows that named auth, prod, secret or sudo in passing (plan
# show-me-all-347-keen-karp P5). Without `tags`, DISPATCH_T3_SKIP_WORDS (empty is off) still matches the title,
# until ask RZ6TvB is answered. The kind is parsed only when the list names one (row_kind_set may fork).
t3_skip_into() {
  local -n t3_o=$1; local t3_v t3_k=${2#- \[ \] }
  [ -n "${T3_OF[$t3_k]+x}" ] || row_holds_load '' "$2"
  t3_v=${T3_OF[$t3_k]:-}
  if [ "${3:-}" = tags ]; then t3_o=${t3_v%%"$ROW_US"*}; else t3_o=${t3_v#*"$ROW_US"}; fi
}

# row_sig <row text> -> a verdict's cache key: the sig of the text the judge rules on (walk.rs sig_text).
row_sig() { row_fact 9 "$1"; }

# policy_sig -> changes whenever the policy does: it dates a verdict, it does not void one (the policy-sig store op, reads.rs).
# Unreadable (a stale binary prints nothing) it fails, and the judge refuses (judge, verdicts.sh), so no verdict is written with an empty sig.
policy_sig() {
  local s; s=$(dispatch_store policy-sig --policy "$DISPATCH_POLICY" --doc "$DISPATCH_CAPABILITIES_DOC") && [ -n "$s" ] ||
    { warn "policy_sig: fleet-dispatch store policy-sig printed nothing (a stale fleet binary?)"; return 1; }
  echo "$s"
}
# skip_cut -> the epoch seconds a cached `skip` verdict's `at` must be at or after to stay in force
# (IN_FORCE_JQ reads `at` with its offset), or nothing when DISPATCH_SKIP_TTL_HOURS is 0 and a skip
# holds until its row, the policy or a failure changes.
skip_cut() { [ "$DISPATCH_SKIP_TTL_HOURS" = 0 ] || echo $(( $(date +%s) - DISPATCH_SKIP_TTL_HOURS * 3600 )); }

# policy_rules -> the policy's rule ids as a JSON array, for ROW_JQ's usable
policy_rules() { judge_rules "$DISPATCH_POLICY" | jq -Rsc 'split("\n") | map(select(length > 0))'; }

# load_gates -- GATE_ST, GATE_WHY, GATE_Q and GATE_SAY by board gate tag: its state (clear, pending or dead),
# hold_for's words, its queue form and gate_wait's clause, for every gate an open row carries, from one `store gates`
# (walkload.rs: it reads the holds and `agent-queue gate --json --all`, the one evaluator, which reads rbw and the board
# once). GATES_OUT keeps the answer as it came, the scope holds with it, for a walk (walk_store). A line naming a row (a
# held #hold/ the hold grants that row by its row, epic or plan id) is keyed <tag>@<row id>, which gate_wait reads for
# that row before the tag's own state. Once a pass: each entry point calls it before its subshells, as fleet_hosts, and
# walk_store when none did. A read that failed leaves GATES_FAILED, and then no board row starts: any row could carry
# a gate that is not clear.
load_gates() {
  [ -z "${GATES_LOADED:-}" ] || return 0
  declare -gA GATE_ST=() GATE_WHY=() GATE_Q=() GATE_SAY=()
  local out t s w q say fail=''
  out=$(dispatch_store gates --hold "${DISPATCH_AGENT_HOLD:-$HERE/agent-hold}") || { fail=${out:-store gates failed}; out=''; }
  GATES_LOADED=1 GATES_FAILED=$fail GATES_OUT=$out
  [ -z "$fail" ] || { say "$fail, so no board row starts this pass"; return 0; }
  while IFS=$'\x1f' read -r t s w q say; do
    [ -z "$t" ] || GATE_ST[$t]=$s GATE_WHY[$t]=$w GATE_Q[$t]=$q GATE_SAY[$t]=$say
  done <<<"${out#*"$ROW_RS"}"
}

# gate_wait <gate tags> [<row id>] -> why the row may not start yet, one clause a gate that is not clear
# (GATE_SAY, worded by fleet queue/gate.rs wait_clause; a tag no line read waits on itself); nothing when
# all are. A gate with a line for <row id> (load_gates: a grant) is read by that line.
gate_wait() {
  local g k out=''
  for g in $1; do
    k=$g
    [ -z "${2-}" ] || [ -z "${GATE_ST[$g@$2]+x}" ] || k="$g@$2"
    [ "${GATE_ST[$k]:-}" = clear ] || out+="${out:+; }${GATE_SAY[$k]:-waits on $g}"
  done
  printf '%s' "$out"
}

# gates_reread <row hashtag>... -- the pass's gates (load_gates), and read again when the row's fresh line carries a gate
# that read did not see, a return's #at/ (ar-5954: promote dropped it and the item started past the gate). agent-queue
# says which unseen tags are gates (state none for the rest); one is enough to re-read every gate, as the pass made it.
# Returns 1 with GATE_ERR when a gate cannot be read, so the row does not start.
gates_reread() {
  local g gout grc=0
  local -a unseen=()
  load_gates
  GATE_ERR=$GATES_FAILED
  [ -z "$GATE_ERR" ] || return 1
  for g in "$@"; do [[ "$g" == desk/?* || -n "${GATE_ST[$g]+x}" ]] || unseen+=("$g"); done
  [ "${#unseen[@]}" -gt 0 ] || return 0
  gout=$(agent-queue gate --json "${unseen[@]}" 2>/dev/null) || grc=$?
  { [ "$grc" = 0 ] || [ "$grc" = 3 ]; } || { GATE_ERR="agent-queue gate exit $grc on ${unseen[*]}"; return 1; }
  jq -e 'select(.state != "none")' <<<"$gout" >/dev/null || return 0
  GATES_LOADED=''; load_gates
  GATE_ERR=$GATES_FAILED
  [ -z "$GATE_ERR" ]
}

# load_sprints <board json> -- SPRINT_ROW (1, or 2 for a row only its window's uncommitted list names) and
# SPRINT_PROJECT (a project with an open or uncommitted sprint row) from one `store sprint-rows`.
load_sprints() {
  local k p i v
  [ -n "$1" ] || return 0   # an empty read (exit 0, no output) is a failed one: sync_sprint_tags must not strip on it
  SPRINT_ROW=() SPRINT_PROJECT=() SPRINT_LOADED=1
  while IFS=$'\t' read -r k p i v; do
    if [ "$k" = row ]; then SPRINT_ROW["$p"$'\t'"$i"]=$v; else SPRINT_PROJECT["$p"]=1; fi
  done < <(dispatch_store sprint-rows <<<"$1")
}

# promote_feed -> `notes board --json`, the copy a promote reads kept DISPATCH_FEED_TTL seconds. One promote
# read the whole board three times (parent_gate, sprint_rows_ready, the brief), and a loop of hand promotes
# (one per row) each read it again: 237 items added in an hour while `notes board --json` held a core at 100%
# (2026-12-01, ar-7228). The facts a promote takes from the feed, a row's brief and `since`, its parent count
# and the sprints, do not move in seconds; a row started meanwhile is refused by the claim, not by this read.
# A failed read returns 1 and caches nothing.
promote_feed() {
  local f=$DISPATCH_FEED_CACHE ttl=$DISPATCH_FEED_TTL out age
  # A file dated in the future (a clock stepped back) is no fresh copy.
  [ "$ttl" -le 0 ] || [ ! -s "$f" ] || { age=$(( $(date +%s) - $(stat -c %Y "$f" 2>/dev/null || echo 0) )); [ "$age" -lt 0 ] || [ "$age" -ge "$ttl" ]; } || { cat "$f"; return 0; }
  out=$(notes board --json 2>/dev/null) || return 1
  if [ "$ttl" -gt 0 ]; then
    mkdir -p "${f%/*}" 2>/dev/null
    # The feed holds every project's rows: the owner alone reads it.
    { (umask 077; printf '%s' "$out" > "$f.$$") && mv -f "$f.$$" "$f"; } 2>/dev/null || rm -f "$f.$$"
  fi
  printf '%s' "$out"
}

# sprint_rows_ready -- load_sprints on first use; a board read that fails loads nothing, so the next use reads again.
sprint_rows_ready() {
  local b
  [ -z "$SPRINT_LOADED" ] || return 0
  b=$(promote_feed) && load_sprints "$b"
  return 0
}

# row_sprint <project> <id> -> 0 when an open sprint holds the row (SPRINT_ROW), else 1: a candidate's
# `sprint`, which RANK_JQ ranks right after a `#requested` row, as `cleanup` ranks a cleanup row, and promote tags the item with.
row_sprint() { if [ -n "${SPRINT_ROW["$1"$'\t'"$2"]:-}" ]; then echo 0; else echo 1; fi; }

# load_pool_idle -- POOL_IDLE, `repo TAB pool` per repo whose CI runs on an idle pool (`store idle-repos`, from
# prometheus), once a process: an entry point calls it in its own shell, so each walk of a pass reads the same pools.
load_pool_idle() {
  [ -z "$POOL_IDLE_LOADED" ] || return 0
  POOL_IDLE_LOADED=1
  POOL_IDLE=$(PROM_TIMEOUT=5 dispatch_store idle-repos "$DISPATCH_CLASSES") || POOL_IDLE=''
}

# load_focus -- FOCUS_PROJECTS: the projects the human put on `#prio/focus` (`notes projects --prio <p> --set focus`),
# space-separated, read once per process. Only what stats and headroom report: a focus turns a project's
# release windows into sprints (window::runs_sprints), it ranks nothing, and nothing is held or skipped for it.
load_focus() {
  [ -n "${FOCUS_PROJECTS+x}" ] && return 0
  FOCUS_PROJECTS=$(notes projects --prios 2>/dev/null | dispatch_store focus-projects)
}

# asker_map -- ASKER_MAP, read once a process: {<row id>: "human" | "agent"} for each row notes' ingest
# record ($NOTES_INGEST) holds. human: an event in the human's words, a `want` of focus, voice, request or
# meeting (their own surfaces, whoever relays them), `--want human` added outside any agent session by
# no named tool (a terminal, the human's Start; fleet-dispatch writes sessionless rows too), or
# #requested written by the human's own hand. agent: the row was added or
# filed and none of those: a session's or queue item's `--want human` (its follow-up: wind-down files
# leftovers that way), one filed from the outbox, or the machine channels notes names (outbox, ask). A row
# the record does not reach is in neither, so its #requested keeps its word. Unreadable, the map is empty.
# Call it in the pass's own shell, not a $( ): a subshell's read is lost.
asker_map() {
  [ -z "${ASKER_MAP:-}" ] || return 0
  ASKER_MAP='{}'
  [ -r "$NOTES_INGEST" ] || return 0
  # shellcheck disable=SC2016
  ASKER_MAP=$({ grep -E '"action":"(added|filed)"|"want":"|"by":"human"' "$NOTES_INGEST" || true; } | jq -sc '
    def human_words: (.want // "") as $w | ((.session_id // "") == "" and ((.by // "") | IN("", "human"))) as $hand
      | ($w | IN("focus", "voice", "request", "meeting")) or ($w == "human" and (.action | IN("added", "dup")) and $hand)
        or ((.by // "") == "human" and $hand and ((.text // .row // .why // "") | test("#requested")));
    [.[] | select((.id // "") != "")] | group_by(.id)
    | map({key: .[0].id, value: (if any(.[]; human_words) then "human"
        elif any(.[]; .action | IN("added", "filed")) then "agent" else empty end)}) | from_entries' 2>/dev/null) ||
    ASKER_MAP='{}'
  [ -n "$ASKER_MAP" ] || ASKER_MAP='{}'
}

# row_asker <row id> -> human or agent, whose words the row's #requested is (asker_map), or nothing
# when the record does not reach the row.
row_asker() { asker_map; jq -r --arg k "$1" '.[$k] // empty' <<<"$ASKER_MAP"; }

# land_wait <slug>: 0 while reap_stuck holds a partial settle_partial parked for its final landing (PARTIAL_LAND_TITLE).
land_wait() { [[ "$(sed -n 2p "$DIR/stuck/$1" 2>/dev/null)" == "$PARTIAL_LAND_TITLE"* ]]; }

# lock_holders -> "<slug><TAB><key>" for every active queue item that holds a lock; fails on an unread queue, so runnable
# never reads a failed read as nothing held. A lock key is "<project>:<path>" (a file the item's work changes) or one
# merge's "<project>/deploy-pr-<N>" and "<project>/after-merge" (below), lowercased. An item holds from its start until
# reap closes it, so a session that ended unreaped still holds. The files of an item are item_files': its worktree's diff
# from the base while it has one here, else the file list of each PR it has open. An item that changes no file (a validate
# item, a check, a design) holds no file, so it needs no rule of its own. A queued item holds only with work in flight
# (no branch:, pr: or open_pr:, none: hc-1865 kept hc-1864 off for 11h, ar-8361) and with no hold: one parked on an ask, an at:,
# an after: or a takes: gate holds nothing, PR or not, and its landing rebases onto what merged meanwhile (ar-10103, parked
# on ask YAqQBN with #6074 open, held agent-runtime/dispatch from 2026-12-17 02:33 behind 11 queued items and about 72 rows).
# Nor does a red item reap holds in review for its watch (watch_wait: reap read its session gone, its PR merged, and the
# close waits on the watch reading OK): one in review whose every pr: has its merged: commit, no partial landing left, whose
# marker was written since its started:, so a --repeat rerun's live session is not read by an old run's marker. Why: ar-3447
# and ar-4665 held agent-runtime/watch for days (ar-8064). Nor a partial settle_partial parked in review (land_wait: reap
# read its session gone after a second run ended without its final landing) whose every pr: and open_pr: is in landed_by,
# agent-land's record of each merge (partial_waits_on's list, by its PARTIAL_REST_JQ, is empty), its marker again newer than
# started:. Why: ucp-4319 held unity-core-playground/tests from 2026-12-07 with both PRs merged (ar-9022). Nor one that sat
# past DISPATCH_ORPHAN_HOURS and waits on the ask reap_stuck posted (queued on it, its marker gone; ar-9811). Either one
# whose rest the PR store reads closed unmerged (schedules-sync prs all --state closed) holds none either: nothing of it is
# in flight, and its ask decides retry or close. A store that cannot be read keeps the hold (ar-9835).
#
# LOCK_JQ is what an item locks, once: lock_holders reads who holds and runnable who waits. in_flight is work of its own in
# flight. named_paths are the repo paths the item's task, title and plan phase name (dir/name.ext, or an extensionless one under
# two directories or more, such as .local/bin/agent-land), which is all the files a queued item can be known by before it has
# changed any; an item that names none locks nothing and starts, and git resolves what two edits of one file make at rebase.
# A path leading with "/" or "~" is outside the repo and is none, and so is a #tag at a word's start (the gates #at/YYYY-MM-DD/HHMM, #ask/<id>/<verb>,
# #pr/<owner>/<repo>/<N> read as a path of two directories) and its untagged form, at/<date> and pr/<owner>/<repo>/<N>,
# so two items waiting on one hour never wait on each other (ar-10654). A real ask/ or after/ directory is still a path. A validate item reads a PR and writes none: it names none, so
# it never waits behind the author's files while the author waits on its verdict (the /code-review high of ar-10415, ar-9852).
# The items a merge leaves are the one lock that is not a file (agent-land deploy_steps and after_merge_steps, slugs
# after-deploy-<N>-... and after-merge-<sha7>-<N>-...): they are ordering, not a collision. merge_keys gives each its merge's
# own key, <project>/deploy-pr-<N>, and an after-merge apply <project>/after-merge too. So one merge's After deploy: steps
# run one at a time and only once that merge's apply is done, and a project's applies run one at a time, while steps of
# different merges run at once. Why: one merge's steps can be a migrate then a restart, and a step checks what its apply
# made live (the /code-review of #6099). Two repos of one project can share a PR number: those merges then wait on each other too.
LOCK_JQ='def words: [(. // "" | tostring) | splits("\\s+") | select(. != "")];
    def in_flight: any(.branch, .pr, .open_pr; words | length > 0);
    def merge_pr: [.slug // "" | (capture("^after-deploy-(?<n>[0-9]+)-"), capture("^after-merge-[0-9a-f]{7}-(?<n>[0-9]+)-")) | .n][0];
    def merge_keys: merge_pr as $n
      | if $n == null then []
        elif (.slug | startswith("after-deploy-")) then ["\(.project)/deploy-pr-\($n)"]
        else ["\(.project)/after-merge", "\(.project)/deploy-pr-\($n)"] end
      | map(ascii_downcase);
    def validating: (.tags | words | index("validate")) != null;
    def named_paths: if validating then [] else [((.task // ""), (.title // ""), (.phase_keys // "" | tostring)) | gsub("(?<![\\w/.~:-])#[^\\s]*"; " ")
      | scan("(?<![\\w/.~:-])(?:(?:[\\w.-]+/)+[\\w-]+\\.[A-Za-z][A-Za-z0-9]*|(?:[\\w.-]+/){2,}[\\w-]+)") | select(test("^(at/[0-9]{4}-[0-9]{2}-[0-9]{2}|pr/[^/]+/[^/]+/[0-9]+$)") | not)] | unique end;
    def lock_keys: if merge_pr != null then merge_keys else (.project as $p | named_paths | map("\($p):\(.)" | ascii_downcase)) end;'

# item_files <session> <open PR refs> -> the repo paths an active item changes, one a line: its worktree's diff from the
# base (committed, staged, unstaged and new files) while that worktree is here (~/.worktrees/<session name>), else the
# file list of each GitHub PR it has open (so_gh_pr_files). What cannot be read is no file: the item holds nothing, and
# git resolves the overlap at rebase. A list is read again only past LOCK_FILES_TTL, so a pass over 20 items is no
# git or gh call each (files_cached).
LOCK_FILES_TTL=120   # seconds; nothing announces a file edited in a worktree, so its list is read again on this cadence
LOCK_PR_TTL=600      # seconds; a PR's file list moves only with a push, and each read is a gh api call (api-clients.md), so it is read at a fifth the rate
item_files() {
  local name=${1#*:} ref
  if [[ "$name" =~ ^[A-Za-z0-9._-]+$ ]] && [ -e "$HOME/.worktrees/$name/.git" ]; then
    files_cached "$LOCK_FILES_TTL" "wt-$name" wt_files "$HOME/.worktrees/$name"
    return 0
  fi
  for ref in $2; do
    [[ "$ref" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+#[0-9]+$ ]] || continue
    files_cached "$LOCK_PR_TTL" "pr-${ref//[\/#]/_}" so_gh_pr_files "${ref%#*}" "${ref##*#}"
  done
  return 0
}

# wt_files <worktree> -> the paths the checkout differs from the base in, where the base is origin/HEAD's (origin/main
# when it has no HEAD) merge base: what its PR will list.
wt_files() {
  local base
  base=$(git -C "$1" merge-base HEAD origin/HEAD 2>/dev/null || git -C "$1" merge-base HEAD origin/main 2>/dev/null) || return 1
  { git -C "$1" diff --name-only --no-renames "$base" && git -C "$1" ls-files --others --exclude-standard; } 2>/dev/null
}

# files_cached <ttl seconds> <key> <command...> -> the command's output, from the file it was kept in while that is
# under <ttl> old; a miss also removes the lists a day old, so the directory holds only recent items. A failed read keeps the last list (touched, so it is not asked again at once), and with none
# keeps an empty one: item_files reads no file from it.
files_cached() {
  local ttl=$1 f="$DIR/lock-files/$2" out; shift 2
  if [ -e "$f" ] && [ $(( $(date +%s) - $(stat -c %Y "$f" 2>/dev/null || echo 0) )) -lt "$ttl" ]; then cat "$f"; return 0; fi
  mkdir -p "$DIR/lock-files" 2>/dev/null
  find "$DIR/lock-files" -type f -mtime +0 -delete 2>/dev/null
  if out=$("$@" 2>/dev/null); then printf '%s\n' "$out" | sed '/^$/d' > "$f.$$" && mv -f "$f.$$" "$f"
  elif [ -e "$f" ]; then touch "$f"
  else : > "$f"; fi 2>/dev/null
  cat "$f" 2>/dev/null
  return 0
}

lock_holders() {
  local f k gone=() q m rest out closed='[]' kind slug project session prs file
  for f in "$DIR"/stuck/*; do
    [ -e "$f" ] || continue
    if watch_wait "${f##*/}"; then k=watch; elif land_wait "${f##*/}"; then k=land; else continue; fi
    gone+=("${f##*/}" "$k" "$(stat -c %Y "$f")")
  done
  q=$(active_items) || return 1
  m='def marked($k): ($ARGS.positional | [range(0; length; 3) as $i | {key: .[$i], value: {k: .[$i + 1], at: (.[$i + 2] | tonumber)}}]
      | from_entries)[.slug] as $t | $t != null and $t.k == $k and $t.at >= (.started // "" | tostring | try fromdateiso8601 catch 0);
    def partial: (.partial // "" | tostring) == "yes";
    def parked_partial: partial and ((.state == "review" and marked("land")) or (.state == "queued" and (.tags // "" | test("(^| )ask:"))));'
  # The PR store is read only while a parked partial still waits on a PR: one read a call then, about 0.2 s beside
  # agent-queue list's 0.5 s (measured 2026-12-16), and none otherwise.
  rest=$(jq -r "$PARTIAL_REST_JQ$m"'select(parked_partial) | partial_rest[]' --args ${gone[@]+"${gone[@]}"} <<<"$q" 2>/dev/null) || return 1
  if [ -n "$rest" ]; then
    # Exit 1 is a repo synced over 30 minutes ago, the rest still printed: a PR it reads closed stays closed.
    # Any other failure reads nothing closed, so every rest keeps its hold.
    out=$(schedules-sync prs all --state closed 2>/dev/null)
    case $? in 0 | 1) closed=$(jq -c 'map("\(.repo)#\(.number)" | ascii_downcase)' <<<"$out" 2>/dev/null) || closed='[]' ;; esac
    [ -n "$closed" ] || closed='[]'
  fi
  # A unit separator, not a tab: a tab is IFS whitespace, and read folds an empty field into the next.
  out=$(jq -r --slurpfile closed <(printf '%s\n' "$closed") "$PARTIAL_REST_JQ$LOCK_JQ$m"'
    def landed: (.pr | words | length) as $n | $n > 0 and (.merged | words | length) >= $n;
    def rest_settled: any(.pr, .open_pr; words | length > 0) and (partial_rest | map(ascii_downcase | IN($closed[0][]) | not) | any | not);
    select(.state != "queued" or (in_flight and .hold == null))
    | select((parked_partial and rest_settled) or (.state == "review" and (partial | not) and landed and marked("watch")) | not)
    | if merge_pr != null then merge_keys[] as $k | "key\u001f\(.slug)\u001f\($k)"
      else "work\u001f\(.slug)\u001f\(.project)\u001f\(.session // "")\u001f\([.open_pr // "", (if (.merged | words | length) == 0 then .pr // "" else "" end)] | map(select(. != "")) | join(" "))\u001f\(named_paths | join(" "))" end' --args ${gone[@]+"${gone[@]}"} <<<"$q" 2>/dev/null) || return 1
  while IFS=$'\x1f' read -r kind slug project session prs named; do
    case $kind in
      key) printf '%s\t%s\n' "$slug" "$project" ;;   # the key, in the third field's place
      work) { item_files "$session" "$prs"; tr ' ' '\n' <<<"$named"; } | sed '/^$/d' | sort -u | while IFS= read -r file; do printf '%s\t%s\n' "$slug" "${project,,}:${file,,}"; done ;;
    esac
  done <<<"$out"
  return 0
}

# row_lane <profile> <project> <lane> <key> -> the lane the row is on: the one given, else the other
# board's, said on stderr; exit 1 when it is on neither. A hand start typed without --agent found
# nothing and was told its open agent row was "no longer open" (2026-11-19).
row_lane() {
  local other=agent
  [ "$3" = human ] || other=human
  if [ -n "$(row_line "$1" "$2" "$3" "$4")" ]; then echo "$3"
  elif [ -n "$(row_line "$1" "$2" "$other" "$4")" ]; then say "start: $4 is on the $other board, so it starts from there"; echo "$other"
  else return 1
  fi
}

# row_priority <raw line> [project] -> the queue priority the row asks for: a bare row is normal, the
# row grammar's default, and a cleanup row is high whatever its #low (walk.rs priority).
row_priority() { local c=1; [ -z "${2:-}" ] || { cleanup_row_set "$2" "$1"; c=$CLEANUP; }; row_fact 12 "$1" "$c"; }

# walk_env -- in the caller's subshell, export what a walk and judged_keys read besides their stdin.
walk_env() {
  export SUGGEST OFF_SAY GATES_FAILED VERDICTS DISPATCH_T3_OBSERVER UNATTENDED_TIER_CEILING DISPATCH_WORKERS \
    DISPATCH_DETAIL_CHARS DISPATCH_KINDS LAB_STAGES DISPATCH_PROFILES DISPATCH_OFF_PROJECTS DISPATCH_CLEANUP_PROJECTS \
    DISPATCH_T3_SKIP DISPATCH_T3_SKIP_WORDS DISPATCH_CLEANUP_NOT DISPATCH_T3_AUTHPR DISPATCH_POLICY \
    DISPATCH_CAPABILITIES_DOC DISPATCH_PROJECT_MAP DISPATCH_CONF DISPATCH_FIX_TRIES DISPATCH_SKIP_TTL_HOURS SAY_QUIET
  export DISPATCH_TODAY="${DISPATCH_TODAY:-$(date +%F)}"
}

# judged_keys -> "<project>\t<lane>\t<key>\t<line sig>\t<details sig>" for the verdict in force on each row, which a
# walk passes by (candidates.rs, `store judged-keys`).
judged_keys() { (walk_env; dispatch_store judged-keys); }

# walk_store <mode> <judged> [judging] -> one `store walk` (candidates.rs) over every lab project: a JSON line a row,
# the tier-3 rows under mode t3, the rows a worker takes under open. The pass's gates, <judged> and idle pools go in on
# stdin. load_gates runs in this shell, so a caller reads GATE_ST after a redirected walk.
walk_store() {
  load_gates
  (walk_env; printf '%s\x1d%s\x1d%s' "${GATES_OUT:-}" "$2" "${POOL_IDLE:-}" |
    dispatch_store walk --mode "$1" ${3:+--judging "$3"})
}

# cmd_candidates -> one JSON line per open row a worker takes (with SUGGEST=1, every agent row too)
# that no verdict holds, with its details. A #plan row waits for inbox-plan and is left out; suggest
# shows it as blocked, and so a row with a gate not yet clear (gate_wait), shown as its `gate_wait`;
# an agent-owned row (`owner`: its #owner/ tag, else its sheet) whose gates all cleared is `gated`: committed
# work, which picks takes with no verdict save `failed` or a compliance skip no sign-off lifts (`signed`,
# compliance_held, ar-10537) (a human-owned row is still judged, since only the verdict says the human's row
# is agent work). `owner` also picks the worker and is the verdict key (ar-7683); `lane` is the owner the
# list was read by, where every write goes. When the gates could not be read (GATES_FAILED) it lists no row
# but under suggest. A project off_project names is no candidate: it says why under OFF_SAY (the `candidates`
# command, and a pass's one judge read, so not once per read), and suggest lists its agent rows with that reason.
cmd_candidates() { walk_store open "$(judged_keys)"; }

# all_open -- candidates without the judged filter: every open, eligible row
all_open() { VERDICTS=/dev/null cmd_candidates; }

# unlisted_projects <project>... -> `<project>\t<why>` for each named project whose agent rows cmd_candidates leaves
# out by the project's own gates, in its order: no lab project of DISPATCH_PROFILES, no lab stage, no repo mapped, no
# checkout here, or a draft, which lists only its stage rollup rows and the rows under them (draft-scope). A project
# listed in full prints nothing, so a row it still leaves out (a hold, a plan) is no project's question. row_state
# reads it: each such row goes on its project's one decision-sheet line (route_rows, plan mighty-dawn P14).
unlisted_projects() {
  local prof name sheet _v stage draft repo w list
  local -A why=()
  # A project read failed is no unlisted project: rc 1, so row-state reads unreadable, never a sheet line for each.
  [ -n "$LAB_STAGES" ] || { say "unlisted_projects: no lab stages (notes projects --stages)" >&2; return 1; }
  for name in "$@"; do why[$name]="it is no lab project of profile $DISPATCH_PROFILES (notes projects)"; done
  for prof in $DISPATCH_PROFILES; do
    list=$(notes --profile "$prof" projects 2>/dev/null) || { say "unlisted_projects: notes --profile $prof projects failed" >&2; return 1; }
    while IFS=$'\t' read -r name sheet _v _; do
      [ -n "$name" ] && [ -n "${why[$name]:-}" ] || continue
      # A stage read that failed is no "no lab stage": rc 1 as above, or a healthy project's rows would join the sheet.
      stage=$(stage_of "$sheet") || { say "unlisted_projects: the lab stage of $name could not be read" >&2; return 1; }
      repo=$(project_repo_path "$name")
      if ! draft=$(stage_scope "$stage"); then w="it has no lab stage (${LAB_STAGES// /, })"
      elif [ -z "$repo" ]; then w="its project map names no repo"
      elif [ ! -d "$repo" ]; then w="no checkout of $repo on ${HOSTNAME%%.*}"
      elif [ -n "$draft" ]; then w="it is a draft (stage $stage): only its stage rollup rows and the rows under them dispatch"
      else w=''; fi
      why[$name]=$w
    done <<<"$list"
  done
  for name in "$@"; do [ -z "${why[$name]}" ] || printf '%s\t%s\n' "$name" "${why[$name]}"; done
}

# cmd_covered -> the projects whose agent rows an untagged worker takes, one a line: each project of
# DISPATCH_PROFILES at stage dev or later (dispatchable; a draft is not listed, though its stage rollup row and the rows under it dispatch, so triage files no new draft row for a worker), with a repo, and not off (off_project; a backfill project is listed, since its rows are agent work that starts later); none
# when no untagged worker reads the agent lane. inbox-triage's lane rule reads it, so a line for one
# of them is filed where the worker reads.
cmd_covered() {
  local prof name sheet repo _v
  workers --reads agent || return 0
  for prof in $DISPATCH_PROFILES; do
    while IFS=$'\t' read -r name sheet _v _; do
      [ -n "$name" ] && [ -z "$(off_project "$name")" ] && dispatchable "$(stage_of "$sheet")" || continue
      repo=$(project_repo_path "$name")
      [ -n "$repo" ] && [ -d "$repo" ] && echo "$name"
    done < <(notes --profile "$prof" projects 2>/dev/null)
  done | sort -u
}
