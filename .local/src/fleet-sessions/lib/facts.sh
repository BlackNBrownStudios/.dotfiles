# shellcheck shell=bash
# fleet-sessions lib/facts.sh: Per-session facts collect reads: asks, panes, git checkout state, main health, queue item and plan, parked lines, remote panels, and the PR facts (pass_store and its wrappers over the Rust PR reads).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# has_commit <repo> <sha> -> 0 when the repo already holds that commit. GIT_NO_LAZY_FETCH=1: in a blob:none
# clone a missing commit reads absent instead of lazy-fetching a pack, which timed the tick out at 120 s
# (2026-12-07, razer-laptop, a 56802-object pack). Same as .local/lib/fleet-worker-panel.sh:197.
has_commit() { GIT_NO_LAZY_FETCH=1 git -C "$1" cat-file -e "$2^{commit}" 2>/dev/null; }
# is_ancestor <repo> <sha> <sha> -> 0 when the first is an ancestor of the second; a commit the clone lacks fails, never fetches.
is_ancestor() { GIT_NO_LAZY_FETCH=1 git -C "$1" merge-base --is-ancestor "$2" "$3" 2>/dev/null; }

# --- facts ------------------------------------------------------------------------------
# The fact reads that call nothing back are store ops (the fleet crate's src/sessions/facts.rs, where each
# rule and its why live), one-line wrappers here under the names collect calls.

# asks_store <op> [flag value]... [-- word...] -> sess_store <op> over the pending asks, as collect read them once
# for its whole pass (PENDING_ASKS; the store keeps every ask ever filed), else read now.
asks_store() { local op="$1"; shift; sess_store "$op" --pending <(printf '%s\n' "${PENDING_ASKS-$(pending_asks)}") "$@"; }

# pending_asks -> "<claude session>\t<ask id>\t<parked_until while parked>" per pending ask and owner line; 1 when
# the store cannot be read, and collect marks its pass blind.
pending_asks() { sess_store pending-asks --root "$ASK_ROOT"; }

# asks_for <claude session id> -> the ids of the pending asks it owns, one per line.
asks_for() { asks_store asks-for -- "$1"; }

# item_asks <live items, jsonl> <item_of's answer> <this session id> <panel rows, jsonl> -> the pending asks
# the item's earlier sessions filed, skipping one a panel row shows live (ar-4650).
item_asks() { asks_store item-asks --panel <(printf '%s\n' "${4:-}") -- "${2:-}" "${3:-}" <<<"$1"; }

# held_asks <live items, jsonl> <item_of's answer> -> the pending asks an item running here holds by an ask: tag (ar-5878).
held_asks() { asks_store held-asks -- "$2" <<<"$1"; }

# handed_asks <qheld: "<ask id>\t<the holding item's sessions>" lines> <this session id> -> the asks a live item
# took over from this session (ar-764), but one it joined after its poster without running the holder.
handed_asks() { asks_store handed-asks -- "$2" <<<"$1"; }

# parked_of <ask ids, comma-separated> -> how many of them pending_asks reads as parked.
parked_of() { asks_store parked-of -- "$1"; }

# heavy_panes -> the panes (<server>/<pane id>) fleet-assess names as holding a heavy process, one per line (ar-290).
heavy_panes() { sess_store heavy-panes --assess "$(command -v fleet-assess || echo "$SESSIONS_BIN/fleet-assess")"; }

# restored_panes <agent-panel rows> -> "<server>/<pane id> <epoch>" of each pane fleet-dispatch restore reopened.
restored_panes() { sess_store restored-panes <<<"$1"; }

# quiet_before <restored_panes lines> <host> <server>/<pane id> <since epoch> -> quiet_before_min, or - (ar-4141).
quiet_before() { sess_store quiet-before -- "$2" "$3" "$4" <<<"$1"; }

# main_state: main_runs JSON (any order) on stdin -> one line per workflow whose latest
# decided run failed: "workflow \t first_red_sha \t last_green_sha|- \t open_epoch|-". The red sha is the
# FIRST failure after the last green (the oldest in the window when there is none), so the
# fact holds still while a red streak runs on, and the suspect range ends where it broke.
# Cancelled, skipped, running, setup-only (MAIN_STREAKS) and FLEET_PARTIAL_RUNS runs decide nothing, so they are passed over,
# and so is a workflow MAIN_LIVE drops (no run in MAIN_STALE_HOURS before the branch's newest run).
# open_epoch is when the newest run after a one-run red started, while the ledger holds it open:
# it may already be green on GitHub, which the ledger shows up to ~20 minutes later (main_health's
# settle). The newest, so an older run stuck queued does not end the wait early; any decided red
# after the first ends it. A second red in the streak, or no later open run, is -.
main_state() {
  jq -r --arg partial "$FLEET_PARTIAL_RUNS" \
    'map(select(.workflowName // "" | test($partial) | not))
     | '"$MAIN_LIVE"' | . as $runs | '"$MAIN_STREAKS"' | .red as $red
     | [$runs[] | select(.workflowPath == $red.workflowPath and (.createdAt // "") > ($red.createdAt // "~"))] as $after
     | (if any($after[]; .status == "completed" and (.setupOnly | not) and (.conclusion // "" | test("^(failure|timed_out|startup_failure)$"))) then null
        else [$after[] | select(.status != "completed") | .createdAt // empty | fromdateiso8601] | max end) as $open
     | [.workflow, $red.headSha, (.green.headSha // "-"), ($open // "-" | tostring)] | @tsv'
}

# pr_stuck: every branch's main_runs JSON on stdin -> "workflow \t newest run id \t branches" per PR-only
# workflow (every run in view a pull_request* event) whose newest completed run on each of its
# FLEET_PR_STUCK_RUNS most recent branches ended startup_failure (a newer run still queued or open reads as started), the conclusion GitHub gives a run that
# starts no job (the ledger keeps no job count). One branch's later run that started clears it, and so
# does MAIN_LIVE dropping a workflow that ran no more. ar-9630: a PR-only, unrequired workflow failing to
# start on every PR read on no row, since main_state reads the default branch alone. Its own row source, not
# main_health's: a red here is no base red, so pr_wait must not park a PR's real red behind it (#5891 review).
pr_stuck() {
  local n="$FLEET_PR_STUCK_RUNS"
  [[ "$n" =~ ^[0-9]+$ ]] && (( n >= 2 )) || n=3   # one branch is that PR's own red; 0 would name every PR-only workflow
  # bounded: a number
  jq -r --argjson n "$n" \
    "$MAIN_LIVE"' | group_by(.workflowPath)[]
     | select(all(.[]; .event // "" | startswith("pull_request")))
     | [group_by(.headBranch)[] | max_by(.createdAt)]
     | sort_by(.createdAt) | reverse | .[:$n]
     | select(length == $n and all(.[]; .conclusion == "startup_failure"))
     | [.[0].workflowName, (.[0].id | tostring), (length | tostring)] | @tsv'
}

# main_health <dir> -> "RED \t <detail> \t <red sha>", "OK" or "UNKNOWN", cached per repo per
# pass. The cache line adds the repo name, and for an UNKNOWN whose ledger is down for a shared cause
# (branch_runs rc 4) a fifth field `ledger`: main_rows folds those repos into one run ledger row.
# A RED's fifth field is its settle epoch, or -: when every red workflow is one red run with a later
# run still open (main_state's open_epoch), the latest of those starts plus FLEET_NIGHTLY_SETTLE_MIN,
# the NIGHTLY row's wait_until, so `fleet-shepherd due` does not escalate a red a later run already
# cleared on GitHub (ar-7198). Suspects' main_red nudges do not wait.
# A red workflow's range is last-green..red on this clone, and its (#N) squash subjects are
# its suspects only when there are FLEET_SUSPECTS_MAX or fewer, kept per workflow for main_blame.
# No green in the window, a range the clone lacks, or a FLEET_DEPLOY_PROBES workflow names nobody.
main_health() {
  local dir="$1" url key h
  url="$(git -C "$dir" remote get-url origin 2>/dev/null)" || { echo OK; return; }
  key="$CACHE/main_$(repo_slug "$dir")"
  pass_fill "$key" main_health_fill "$dir" "$url" "$CACHE/blame_$(repo_slug "$dir")"
  h="$(cut -f1-3 "$key")"
  [ "${h%%$'\t'*}" != UNKNOWN ] || blind_row   # this row read a failed ledger, or a row of the repo before it did
  printf '%s\n' "$h"
}

# main_health_fill <dir> <origin url> <blame>: main_health's line, under pass_fill, its suspects in <blame>.
main_health_fill() {
  local dir="$1" url="$2" blame="$3" base b runs st wf red green open settle=0 wfs="" sha="" range one named p rc=0
  : > "$blame"
  pr_stuck_fill "$dir" "$url"   # its own read of the ledger, whatever main's was
  base="$(default_base "$dir")"
  b="${base#*/}"
  # Could not look is not green: say so, so the shepherd never reads a dead gh, or runs main_state
  # cannot read, as healthy.
  runs="$(branch_runs "$dir" "$b")" || rc=$?
  if [ "$rc" -eq 4 ]; then printf 'UNKNOWN\t-\t-\t%s\tledger\n' "$(basename "$url" .git)"; return 0; fi
  if [ "$rc" -ne 0 ] || ! st="$(main_state <<<"$runs")"; then printf 'UNKNOWN\t-\t-\t%s\n' "$(basename "$url" .git)"; return 0; fi
  while IFS=$'\t' read -r wf red green open; do
    [ -n "$wf" ] || continue
    [ -n "$sha" ] || sha="$red"
    if [ "$open" = - ] || [ "$settle" = - ]; then settle=-
    elif (( open + FLEET_NIGHTLY_SETTLE_MIN * 60 > settle )); then settle=$(( open + FLEET_NIGHTLY_SETTLE_MIN * 60 )); fi
    named=""
    if [ -n "$FLEET_DEPLOY_PROBES" ] && [[ $wf =~ $FLEET_DEPLOY_PROBES ]]; then range="probes a deployment"
    elif [ "$green" = - ]; then range="no green in window"
    elif ! has_commit "$dir" "$red" \
         || ! has_commit "$dir" "$green"; then range="range not in clone"
    else
      range="$(GIT_NO_LAZY_FETCH=1 git -C "$dir" log --format=%s "$green..$red" 2>/dev/null | grep -oE '\(#[0-9]+\)$' | tr -dc '0-9\n' | sort -un | tr '\n' ' ')"
      range="${range% }"
      if [ -z "$range" ]; then range="no PR in range"
      elif [ "$(wc -w <<<"$range")" -le "$FLEET_SUSPECTS_MAX" ]; then named="$range"; range="#${range// / #}"
      else range="$(wc -w <<<"$range") PRs since green"; fi
    fi
    # No green: the oldest red in view slides as runs age out, so that fact names no sha.
    if [ "$green" = - ]; then one="$wf ($range)"; else one="$wf @${red:0:8} ($range)"; fi
    wfs="${wfs:+$wfs, }$one"
    for p in $named; do printf '%s\t%s\n' "$p" "$one" >> "$blame"; done
  done <<<"$st"
  # Every field non-empty: read with a tab IFS folds an empty field into the next.
  if [ -n "$wfs" ]; then printf 'RED\t%s\t%s\t%s\t%s\n' "$wfs" "${sha:0:8}" "$(basename "$url" .git)" "$settle"
  else echo OK; fi
}

# pr_stuck_fill <dir> <origin url>: the repo's pr_stuck lines, each with the repo name, in $CACHE/prstuck_<slug>
# for main_rows (none: no file). Run by main_health's fill before it reads main, so a main the ledger cannot answer
# for does not hide it.
pr_stuck_fill() {
  local slug f t all
  slug="$(repo_slug "$1")" || return 0
  f="$CACHE/prstuck_$slug" t="$CACHE/.prstuck_$slug.$BASHPID"   # the temp is dot-named: main_rows globs prstuck_*
  all="$(runs_all "$1")" && [ -s "$all" ] || return 0
  pr_stuck 2>/dev/null < "$all" | awk -F'\t' -v r="$(basename "$2" .git)" 'NF { print $0 "\t" r }' > "$t"
  if [ -s "$t" ]; then mv -f "$t" "$f"; else rm -f "$t"; fi
}

# main_blame <dir> <PR> -> the red workflows of <dir>'s main whose suspects name <PR>, comma-joined;
# rc 1 for none. It runs main_health itself (a cache hit after the first), so its file is always there. Only those are its merge's to fix: agent-10's #2983
# was a suspect of Drop closed gates alone, and its close verdict also held it for iOS release, Phone
# release, Release builds and Slim tour, reds whose ranges did not name it (ar-3985).
main_blame() {
  main_health "$1" > /dev/null
  awk -F'\t' -v p="$2" '$1 == p { out = out (out == "" ? "" : ", ") $2 } END { if (out == "") exit 1; print out }' \
    "$CACHE/blame_$(repo_slug "$1")" 2>/dev/null
}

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

# dirty_names <paths, one per line>: the first FLEET_DIRTY_NAMES of them for a reason, "+N more"
# past that; - when there are none. "1 dirty file(s)" alone sent agent-18 (2026-11-04) and the
# human guessing: the one file was a submodule Unity had re-imported.
dirty_names() {
  awk -v k="$FLEET_DIRTY_NAMES" 'NF { n++; if (n <= k) s = s (n > 1 ? ", " : "") $0 }
    END { if (n > k) s = s ", +" (n - k) " more"; print (n ? s : "-") }' <<<"$1"
}

# pass_base <dir>: default_base after this pass's fetch of <dir>; the base reader a pass hands unlanded_files.
pass_base() { fetch_once "$1"; default_base "$1"; }

# sync_facts <dir> <base> -> "behind conflicts fork": commits on the base this branch lacks,
# whether merging the base in would conflict (yes|no), and on a conflict the merge base (else
# -). merge-tree touches no checkout. The merge base moves only when the branch takes the base
# in, so it names one conflict across pushes and the base moving on.
sync_facts() {
  local d="$1" base="$2" behind conflicts=no fork=-
  behind="$(git -C "$d" rev-list --count "HEAD..$base" 2>/dev/null)" || { echo "- - -"; return; }
  if [ "$behind" -gt 0 ]; then
    git -C "$d" merge-tree --write-tree --no-messages "$base" HEAD >/dev/null 2>&1
    case $? in 0) ;; 1) conflicts=yes ;; *) conflicts=- ;; esac
  fi
  [ "$conflicts" = yes ] && fork="$(git -C "$d" merge-base "$base" HEAD 2>/dev/null)"
  echo "$behind $conflicts ${fork:--}"
}

# off_default_checkouts -> each checkout stow deploys (the two dotfiles-drift reads) that is not on
# its default branch, one per line. Worktrees are never in it: a branch is what they are for.
# The local answer (merge_proof_branch) settles the usual case, so a clean pass costs no gh call. Each is its real path,
# which is how a session's cwd reads.
off_default_checkouts() {
  local d cur base rem
  for d in "$PUB" "$PRIV"; do
    [ -e "$d/.git" ] || continue
    cur="$(git -C "$d" symbolic-ref -q --short HEAD)"
    rem="$(canonical_remote "$d")"
    [ -n "$cur" ] && [ "$cur" = "$(MERGE_PROOF_REMOTE="$rem" merge_proof_branch "$d")" ] && continue
    base="$(default_base "$d")"
    [ "$cur" = "${base#*/}" ] || realpath "$d"
  done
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

# pr_of_head <dir> <branch> -> prs_for's row for the PR that holds this clone's HEAD, or nothing.
# A PR whose head commit is HEAD wins whatever its head branch is: a slot branch is reused and its
# work can go out on another branch (2026-11-07: agent-20 landed as #1500 via all-sources-p5-scoring,
# and the older closed #1490 of the same name was named the blocker). Else an open PR of the local or
# upstream branch name whose head holds HEAD, else the newest of them, except a closed one that does not hold
# HEAD: that is an old PR. Open first: slot branch `agent-69` with upstream refactor/ar-88-delete-batch-rerun read the
# bare name's old merged #2125, not the open #2014 its upstream heads, and its row "no PR" (ar-1582).
# A worker's checkout passes its <head> and <upstream branch> (worker_git_facts); <dir> is then this
# machine's clone of its repo, which may not have that head.
pr_of_head() {
  local d="$1" branch="$2" head="${3:-}" up="${4:-}" row s o hit key named
  if [ -z "$head" ]; then
    head="$(git -C "$d" rev-parse HEAD 2>/dev/null)" || return 0
    up="$(git -C "$d" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null)"; up="${up#*/}"
  fi
  # The PR store lists every PR of the repo (thousands of rows): awk picks the few rows a bash
  # read loop would have walked one by one (849K of a pass's 1M trace lines, 2026-11-16), from the
  # pass file, not a copy through $(...) and here-strings (half of the lookup's 70 ms, ar-8333).
  key="$(prs_key "$d")" || return 0
  prs_fill "$d" "$key"
  [ -s "$key" ] || return 0
  hit="$(awk -F'\t' -v h="$head" '$5 == h { print; exit }' "$key")"
  [ -z "$hit" ] || { printf '%s\n' "$hit"; return; }
  # A branch cut from the default branch tracks it: that name is no PR of its own.
  if [ -n "$up" ]; then hit="$(default_base "$d")"; [ "$up" != "${hit#*/}" ] || up=""; fi
  # Names go in by ENVIRON, not -v, which would read a backslash in a branch name as an escape.
  named="$(PR_BRANCH="$branch" PR_UP="$up" awk -F'\t' 'BEGIN { b = ENVIRON["PR_BRANCH"]; u = ENVIRON["PR_UP"] } $1 == b || (u != "" && $1 == u)' "$key")"
  [ -n "$named" ] || return 0
  while IFS= read -r row; do
    IFS=$'\t' read -r _ _ s _ o _ <<<"$row"
    [ "$s" = OPEN ] && is_ancestor "$d" "$head" "$o" && { printf '%s\n' "$row"; return; }
  done <<<"$named"
  while IFS= read -r row; do
    IFS=$'\t' read -r _ _ s _ o _ <<<"$row"
    if [ "$s" = CLOSED ] && ! is_ancestor "$d" "$head" "$o"; then continue; fi
    printf '%s\n' "$row"; return
  done <<<"$named"
}

# pr_for_head <dir> <branch> <ahead> [<head> <upstream branch>] -> the PR row git_facts reads: pr_of_head's,
# unless HEAD has files the base lacks and that PR is missing, or finished without holding HEAD; then the
# open PR whose head holds HEAD (pr_holding_head) when there is one. Work that went out on another head
# branch is found by HEAD, not by the slot name's old PR (ar-1582). A finished PR whose head this clone
# lacks stays: nothing says it does not hold HEAD. A HEAD this clone lacks (a worker's unpushed one)
# is held by no PR here, so it scans none. A worker's checkout passes <head> and <upstream>.
pr_for_head() {
  local d="$1" branch="$2" ahead="$3" head="${4:-HEAD}" up="${5:-}" row s o held
  row="$(pr_of_head "$d" "$branch" "${4:-}" "$up")"
  IFS=$'\t' read -r _ _ s _ o _ <<<"$row"
  [ "$ahead" -gt 0 ] && has_commit "$d" "$head" || { [ -z "$row" ] || printf '%s\n' "$row"; return 0; }
  if [ -z "$row" ] || { [ "$s" != OPEN ] && has_commit "$d" "$o" \
       && ! is_ancestor "$d" "$head" "$o"; }; then
    held="$(pr_holding_head "$d" "$head")"
    [ -z "$held" ] || row="$held"
  fi
  [ -z "$row" ] || printf '%s\n' "$row"
}

# pr_holding_head <dir> -> prs_for's row for the oldest OPEN PR whose head holds this clone's HEAD
# (the nearest of a stack, which lands it first), or nothing. A stacked branch has no PR of its own when its commits went out inside the PR of the
# branch built on it (ar-82: agent-51 feat/tourney-daily-cap inside #1674). pr_for_head asks only
# when HEAD has files the base lacks, so a HEAD still on the base, held by every PR, never asks.
# A worker's checkout passes its <head>, as pr_of_head.
# One walk answers for every open PR: the heads this clone has (cat-file), then those that descend from HEAD
# (rev-list --ancestry-path lists a tip only when HEAD is its ancestor), where a merge-base call per PR cost
# 230 ms on dotfiles' 57 open PRs (ar-8333).
pr_holding_head() {
  local d="$1" head key heads desc
  head="$(GIT_NO_LAZY_FETCH=1 git -C "$d" rev-parse -q --verify "${2:-HEAD}^{commit}" 2>/dev/null)" || return 0
  key="$(prs_key "$d")" || return 0
  prs_fill "$d" "$key"
  heads="$(awk -F'\t' '$3 == "OPEN" { print $5 }' "$key" \
    | GIT_NO_LAZY_FETCH=1 git -C "$d" cat-file --batch-check='%(objectname) %(objecttype)' 2>/dev/null | awk '$2 == "commit" { print $1 }')"
  [ -n "$heads" ] || return 0
  # shellcheck disable=SC2086  # one sha a word
  desc="$(GIT_NO_LAZY_FETCH=1 git -C "$d" rev-list --ancestry-path "^$head" $heads 2>/dev/null)" || return 0
  # Rows are newest first, so the last hit is the oldest.
  printf '%s\n%s\n' "$head" "$desc" | awk -F'\t' 'NR == FNR { if ($1 != "") held[$1]; next } $3 == "OPEN" && $5 in held { hit = $0 } END { if (hit != "") print hit }' - "$key"
}

# merged_inpr <state> <ahead> <based> -> 1 when a HEAD past its PR head is still nothing new: the PR is
# MERGED and the commits after it hold no file the base lacks (ahead 0: a merge of the default branch, or
# the squashed commits a deleted PR branch no longer holds), else 0. ar-5151: dotfiles-agent-4 on
# razer-laptop merged origin/main after #2798 and read STALLED "commits after merged PR" for four days, so
# its wind-down never closed the window. Only a measured 0 counts: ahead_files reads 0 when HEAD has no
# merge base with the base, so <based> (1: HEAD shares history with the base) must hold too.
merged_inpr() {
  [ "$1" = MERGED ] && [ "$2" = 0 ] && [ "$3" = 1 ] && echo 1 || echo 0
}

# One session's facts as the session_bucket arguments after status/plan/asks/heavy/idle,
# plus branch, sync, the PR head and the dirty names (last: they may hold spaces):
# "git dirty ahead pr state ci in_pr branch behind conflicts fork oid names". <shell job> is the
# open job of the session's background shell, for gate_ci (- when it has none); <chain> is chain_hold's answer;
# <foreign> (1) marks a repo the session edited that is not its cwd (dirty_paths).
git_facts() {
  local d="$1" edited="${2:-}" shell="${3:--}" chain="${4:-}" foreign="${5:-}" branch dirty=0 paths ahead base prb pr state ci oid red inpr=1 head
  [ -d "$d" ] || { echo "gone 0 0 - - - 1 - - - - - -"; return; }
  git -C "$d" rev-parse --git-dir >/dev/null 2>&1 || { echo "0 0 0 - - - 1 - - - - - -"; return; }
  branch="$(git -C "$d" rev-parse --abbrev-ref HEAD 2>/dev/null)"
  # A session working in a store reads other writers' files and store-sync's unpushed commit there (ar-3883).
  store_landed "$(git -C "$d" rev-parse --show-toplevel 2>/dev/null)" && { echo "1 0 0 - - - 1 ${branch:--} 0 no - - -"; return; }
  fetch_once "$d"
  paths="$(dirty_paths "$d" "$edited" "$foreign")"
  [ -n "$paths" ] && dirty="$(wc -l <<<"$paths")"
  base="$(default_base "$d")"
  ahead="$(unlanded_files "$d" "$base" pass_base)"
  IFS=$'\t' read -r prb pr state ci oid red < <(pr_for_head "$d" "$branch" "$ahead")
  [ "${state:-}" = OPEN ] && ci="$(open_pr_ci "$d" "$prb" "$pr" "$oid" "$ci" "$red" "$shell" "$chain")"
  if [ -n "${oid:-}" ]; then
    head="$(git -C "$d" rev-parse HEAD)"
    # HEAD is in the PR when it is the PR head or behind it; an unknown oid means the
    # remote holds commits this clone lacks, which is also "nothing new here". HEAD already
    # in the base is landed too: a reused slot branch keeps its name, so its newest PR by
    # name is an old one whose head this HEAD has moved past.
    if [ "$head" != "$oid" ] && has_commit "$d" "$oid" \
       && ! is_ancestor "$d" HEAD "$oid" \
       && ! is_ancestor "$d" HEAD "$base"; then inpr=0; fi
  fi
  [ "$inpr" = 0 ] && inpr="$(merged_inpr "${state:-}" "$ahead" "$(git -C "$d" merge-base HEAD "$base" >/dev/null 2>&1 && echo 1)")"
  echo "1 $dirty $ahead ${pr:--} ${state:--} ${ci:--} $inpr ${branch:--} $(sync_facts "$d" "$base") ${oid:--} $(dirty_names "$paths")"
}

# worker_clone <main checkout> <origin url> -> this machine's clone of the repo a worker's checkout is in,
# or nothing: the path of the worker's main checkout (a worker clones each repo where this machine has
# it, the roster's fleet_repos) when it is here with the same origin repo (url_repo, so an https and an
# ssh spelling match). Repo-wide reads (the PR store, main health, the run ledger) go through it; nothing
# reads its tree as the worker's.
worker_clone() {
  local d="$1" url="$2" here
  [ -n "$d" ] && [ -n "$url" ] || return 0
  here="$(git -C "$d" remote get-url origin 2>/dev/null)" || return 0
  { [ "$here" = "$url" ] || [ "$(url_repo "$here")" = "$(url_repo "$url")" ]; } && printf '%s\n' "$d"
  return 0
}

# worker_git_facts <worker row> <clone here|-> <shell job> [<chain>] -> git_facts' line for a session on a fleet worker,
# from the `git` the worker read (fleet-worker-panel.sh), its PR looked up in <clone>'s PR store by its head
# and branch as pr_of_head does; a checkout with no commit has no PR. HEAD is in the PR as git_facts reads
# it when this clone has HEAD (it was pushed); a HEAD only the worker has is in it unless it carries
# commits no remote holds. behind, conflicts and fork are not read on a worker (-). A row with no `git`,
# or a repo with no clone here, is a read with a gap: named unreadable and blind_row, so tick keeps the
# row's last cells.
worker_git_facts() {
  local d="$2" shell="${3:--}" chain="${4:-}" f g branch head up unpushed ahead based paths dirty prb pr state ci oid red inpr=1
  # One jq: host, in, origin, branch, head, upstream, unpushed, ahead, based, then each dirty path on its own line.
  mapfile -t f < <(jq -r '.host // "a worker", (.git // {} | (.in // "-"), .origin // "-", .branch // "-", .head // "",
    .upstream // "", .unpushed // 0, .ahead // 0, (if .based == true then 1 else 0 end), (.dirty // [])[])' <<<"$1" 2>/dev/null)
  g="${f[1]:--}"
  case "$g" in
    gone|0|1) ;;
    *) unreadable "git facts on ${f[0]:-a worker}"; blind_row; g=0 ;;
  esac
  [ "$g" = 1 ] || { echo "$g 0 0 - - - 1 - - - - - -"; return; }
  branch="${f[3]:--}" head="${f[4]:-}" up="${f[5]:-}" unpushed="${f[6]:-0}" ahead="${f[7]:-0}" based="${f[8]:-0}"
  paths="$(printf '%s\n' "${f[@]:9}")"; dirty=$(( ${#f[@]} - 9 ))
  if [ "$d" = - ]; then
    unreadable "PR store for ${f[2]} (no clone here)"; blind_row
  elif [ -n "$head" ]; then
    IFS=$'\t' read -r prb pr state ci oid red < <(pr_for_head "$d" "$branch" "$ahead" "$head" "$up")
    [ "${state:-}" = OPEN ] && ci="$(open_pr_ci "$d" "$prb" "$pr" "$oid" "$ci" "$red" "$shell" "$chain")"
  fi
  if [ "${oid:--}" != - ] && [ "$head" != "$oid" ]; then
    if has_commit "$d" "$head"; then
      has_commit "$d" "$oid" \
        && ! is_ancestor "$d" "$head" "$oid" \
        && ! is_ancestor "$d" "$head" "$(default_base "$d")" && inpr=0
    elif [ "$unpushed" -gt 0 ]; then inpr=0; fi
  fi
  [ "$inpr" = 0 ] && inpr="$(merged_inpr "${state:-}" "$ahead" "$based")"
  echo "1 $dirty $ahead ${pr:--} ${state:--} ${ci:--} $inpr $branch - - - ${oid:--} $(dirty_names "$paths")"
}

# activity_line <status> <open job> <doing> <dir|-> <branch> <head sha|-> <now epoch> -> what the
# session is doing now, for the ACTIVITY column on Sessions (nc-41), first match wins:
# parked; testing (a test command runs); building (a Unity authoring run); editing (busy, its last tool call an edit); waiting on
# <workflow> <N>m (a run on its head still open in the run ledger, the oldest, N since it was
# queued, +K for the others); red on <workflow>[, ...] (MAIN_STREAKS over its head's runs); gating
# (a gate command runs); else the status word. CI is read only for a <dir> given (a branch off the
# default one), at <head>, else HEAD. The ledger lags a run by up to one schedules-sync pass (10m).
activity_line() {
  local status="$1" ojob="$2" doing="$3" d="$4" br="$5" head="$6" now="$7" runs ci=""
  [ "$status" = parked ] && { echo parked; return; }
  [ "$ojob" = test ] && { echo testing; return; }
  [ "$ojob" = build ] && { echo building; return; }
  if [ "$status" = busy ] && [ -n "$EDIT_TOOLS_RE" ] && [[ "$doing" =~ ^($EDIT_TOOLS_RE)(:|$) ]]; then echo editing; return; fi
  if [ "$d" != - ]; then
    [ "$head" != - ] || head="$(git -C "$d" rev-parse -q --verify HEAD 2>/dev/null || echo -)"
    if [ "$head" != - ] && runs="$(branch_runs "$d" "$br")"; then
      # bounded: a number, flag or timestamp
      ci="$(jq -r --arg h "$head" --argjson now "$now" '
        map(select(.headSha == $h))
        | (map(select(.status != "completed")) | sort_by(.createdAt)) as $open
        | if ($open | length) > 0 then
            "waiting on \($open[0].workflowName) \([($now - ($open[0].createdAt | fromdateiso8601)) / 60 | floor, 0] | max)m"
            + (if ($open | length) > 1 then " +\(($open | length) - 1)" else "" end)
          else ['"$MAIN_STREAKS"' | .workflow] | if length > 0 then "red on \(join(", "))" else empty end
          end' <<<"$runs" 2>/dev/null)"
    fi
  fi
  if [ -n "$ci" ]; then echo "$ci"; return; fi
  { [ "$ojob" = gate ] || [ "$ojob" = queue ]; } && { echo gating; return; }
  echo "${status:--}"
}

# parked_lines <agent-panel lines> -> one agent-panel-shaped line, status parked, per park ledger in PARKED_DIR
# whose place no live claude holds again, unless its tmux pane is gone (park_pane_gone in facts.rs).
parked_lines() { sess_store parked-lines --dir "$PARKED_DIR" <<<"$1"; }

# item_of <qitems> <session id> <server:tmux session> <claudes in that tmux session> <claude start epoch|->
# -> the queue item this session worked: own:<slug>[,<slug>...] while any runs here (every one,
# so a merged side item never hides the one still open), moved:<slug> moved on
# (<where>) once it is done, requeued or running elsewhere, or -; a done item cancelled or failed reads (cancelled[ pr <n>])
# or (failed[ pr <n>]), and any other match outranks it. sessions: (Claude session ids)
# is the match for an item that records them. session: (the tmux session) counts only for one that
# records none, when one claude lives there, and a done item by it only when it finished after this
# claude started: worktree names are recycled (fleet-dispatch claude_gone reads the same rule).
# A fleet worker's row is <host>@<server>:<session>, while its item records the bare <server>:<session>: with its
# sessions: id it is here too (ar-5878: every razer row read moved:, so its item's asks and plan went unread).
# An item still running or waiting here wins over one that moved on; an item that recorded no
# session: (added by hand, `add --running`) is here when it names this Claude session, and
# here:<slug> is one waiting here, which decides no bucket but names the item on the row. An item whose host: names
# another machine than the row's (the <host>@ prefix of a worker's row, else FLEET_HOST) is that machine's unless this
# session is the newest in its sessions:: joined by the tmux name alone it is no match (worktree and tmux names repeat
# on every machine), and joined by an older session id it moved on, never here (ar-8936).
# review:<slug> is one this session parked in review/: its open PR is the item's, and
# fleet-dispatch's reap owns it once the session ends (own_parked_pr gives a red one a fix-ci session and a green one a lander),
# so the session is finished. 2026-11-11 such sessions read "PR open" as unfinished, wind-down
# refused, and the reap, which waits for the session to end, never took over. A - or moved: answer whose
# open PR another open item names in its pr: is handed to that item instead (collect's handed:, ar-5184), and any
# answer but review: whose open PR a live land step names, to that step (handed_item, ar-9523).
item_of() {
  awk -F'\t' -v sid="$2" -v me="$3" -v solo="$4" -v start="$5" -v local_host="${FLEET_HOST:-}" '
    function mine_sid(list,   n, a, i) { n = split(list, a, " "); for (i = 1; i <= n; i++) if (a[i] == sid) return 1; return 0 }
    function last_sid(list,   n, a) { n = split(list, a, " "); return n ? a[n] : "" }
    BEGIN { bare = me; sub(/^[^@:]*@/, "", bare); rhost = (bare != me) ? substr(me, 1, index(me, "@") - 1) : local_host }
    {
      bysid = (sid != "" && mine_sid($3)); bysess = (solo == 1 && $2 == me && $3 == "-")
      if (!bysid && !bysess) next
      onhost = ($8 == "" || $8 == "-" || rhost == "" || $8 == rhost || (sid != "" && last_sid($3) == sid))
      if (!bysid && !onhost) next
      if (($1 == "running" || $1 == "waiting" || $1 == "review") && onhost && ($2 == me || (bysid && ($2 == "-" || $2 == bare)))) {
        if ($1 == "running") own = own (own == "" ? "" : ",") $4
        else if ($1 == "review") { if (rev == "") rev = $4 " pr " ($6 == "" ? "-" : $6); next }
        if (hereslug == "") hereslug = $4
        here = 1; next
      }
      if ($1 == "done" && !bysid && !(start ~ /^[0-9]+$/ && $5 + 0 >= start + 0)) next
      # A done item that gave its work up (cancelled or failed) says so, with the PR it recorded: its open PR then stays
      # with the item (pr_left). Any other match outranks it, so a retry queued or running elsewhere is never hidden.
      if (moved != "" && !gaveup) next
      gaveup = ($1 == "done" && ($7 == "cancelled" || $7 == "failed"))
      where = gaveup ? $7 ($6 != "-" && $6 != "" ? " pr " $6 : "") : ($1 == "done" || $1 == "queued") ? $1 : $1 " in " $2
      moved = $4 " moved on (" where ")"
    }
    END {
      if (own != "") print "own:" own
      else if (here) print "here:" hereslug
      else if (rev != "") print "review:" rev
      else if (moved != "") print "moved:" moved
      else print "-"
    }' <<<"$1"
}

# item_plan <islugs: the comma list of this session's item slugs, or -> <started epoch> <fallback plan> -> the plan this
# session wrote for its item (one-shot step 1: ~/.claude/plans/<slug>.md), the first slug's that exists, else the fallback.
# A file older than this claude is an earlier run's of a reused slug. It outranks the plan the transcript last landed against
# or ticked (collect), so a session that ticked a phase in another plan reads its own (ar-379).
item_plan() {
  local sl f
  if [[ "${2:-}" =~ ^[0-9]+$ ]]; then
    while IFS= read -r sl; do
      f="$HOME/.claude/plans/$sl.md"
      [ -f "$f" ] && [ "$(stat -c %Y "$f")" -ge "$2" ] && { printf '%s\n' "$f"; return 0; }
    done < <(tr ',' '\n' <<<"${1#-}" | grep .)
  fi
  printf '%s\n' "${3:--}"
}

# canonical_plan <plan file|-> -> the plan phases are read from: the one home of the plan, ~/.agent/plans, never a
# plan-mode copy. A file under ~/.claude*/plans that is a real file (an account whose plans dir claude-acct has
# not linked to _live, a peer store-sync has not reached) is a copy that goes stale: 2026-11-18 the tilecast
# coordinator read 0/5 overdue from one while 2/5 had landed in the canonical plan (ar-3465). A link into
# ~/.agent/plans already is the canonical file. The copy's canonical is _live/<same name>, else the one live
# project dir (not _archive, _unscoped) that holds a file of that name, links followed; with neither, or when the
# candidate is older than the copy (an earlier run's plan of a reused slug, as item_plan rejects), the copy is all
# there is.
canonical_plan() {
  local f="$1" b="${1##*/}" home="$PLANS_STORE" c r
  [[ "$f" == "$HOME"/.claude*/plans/*.md && -f "$f" ]] || { printf '%s\n' "$f"; return 0; }
  r="$(realpath -q -- "$f" 2>/dev/null)" || r="$f"
  [[ "$r" == "$home"/* ]] && { printf '%s\n' "$f"; return 0; }
  if [ -f "$home/_live/$b" ]; then c="$home/_live/$b"
  else
    c="$(find -L "$home" -mindepth 2 -maxdepth 2 -name "$b" -type f -not -path "$home/_*" 2>/dev/null)"
    [ -n "$c" ] && [ "$(wc -l <<<"$c")" -eq 1 ] || c=
  fi
  if [ -n "$c" ] && [ "$(stat -L -c %Y "$c")" -ge "$(stat -c %Y "$f")" ]; then printf '%s\n' "$c"; else printf '%s\n' "$f"; fi
}

# own_slugs <item_of's answer> -> the comma list of slugs it joined to this session (own:a,b running here, or
# the one waiting here), else nothing. They are the session's own work, not a phase handed off, so they hold no
# plan phase: the phase is this session's next one until it lands (ar-475: dotfiles-agent-4 read DONE while P4
# was its own running item, joined by sessions: alone).
own_slugs() {
  case "$1" in own:* | here:*) local s="${1#*:}"; printf '%s' "${s%% *}" ;; esac
}

# chain_hold <queue lines: q_row> <comma list of a session's item slugs> <item_of's relation> -> the slug of another session's item
# that one of the session's live items is `after:` and that is not done, else nothing. agent-land's stack_gate refuses to
# merge (exit 4) while any `after:` item has not closed ok, before any gate runs: a red Merge gate line is that refusal,
# not the PR's own red (ar-4314: unity-core-playground #3076 and #3083 read STALLED CI red, 2026-11-21), and a green PR
# is held, not stalled (ar-4420: %305 and %312 read STALLED green, not merged, 2026-11-21). A queued dependency holds it
# too. A dependency that is done, ok or not, is no wait: ok releases it, and any other close never does, which is the
# session's to resolve. One of the session's own slugs is no wait either: it holds nothing back that the session is not
# itself doing.
chain_hold() {
  case "${3:-}" in own | review | here) ;; *) return 0 ;; esac
  [ -n "${2:-}" ] && [ "${2:--}" != - ] || return 0
  jq -rn --arg own ",$2," '[inputs] as $all
    | [$all[] | select(.state != "done" and (.slug as $s | $own | contains("," + $s + ",")))
        | (.after // "") | split(" ")[] | select(. != "" and (. as $d | $own | contains("," + $d + ",") | not))] as $deps
    | first($all[] | select(.state != "done" and (.slug as $s | $deps | any(. == $s))) | .slug) // empty' <<<"$1" 2>/dev/null
}

# dispatch_tag <collect's items: "<slug>\t<project>: <slug>" lines> <item_of's relation> <its comma list of slugs>
# -> the row's [dispatch: <project>: <slug>] tag, else -. It is the row's own item by item_of's join (own, here,
# review), never its tmux lane: a recycled lane would show the previous Claude's item (ar-860).
dispatch_tag() {
  local d=
  case "$2" in own | here | review) d="$(awk -F'\t' -v sl=",$3," 'index(sl, "," $1 ",") { print $2; exit }' <<<"$1")" ;; esac
  printf '%s' "${d:--}"
}

# handoff_of <items: collect's qhand, the jsonl of doc+ask items with a report and an ask> <item_of's answer> -> "<ask id>\t<doc>"
# when the item is of a doc+ask kind (kinds.json `exit`, by the item's `type`) and has handed its work
# over: its `report` doc exists and its `ask` is filed. That ask is the deliverable, so it is not the
# session's open question, and the item has moved on. Else nothing.
handoff_of() {
  local slug="${2#*:}" ask doc
  case "$2" in own:* | moved:*) ;; *) return 0 ;; esac
  [ -n "$1" ] || return 0
  IFS=$'\t' read -r ask doc < <(jq -r --arg s "${slug%% *}" 'select(.slug == $s) | [.ask, .report] | @tsv' <<<"$1" 2>/dev/null)
  [ -n "${ask:-}" ] && [ -f "${doc/#\~/$HOME}" ] && compgen -G "$ASK_ROOT/*/$ask.md" >/dev/null && printf '%s\t%s\n' "$ask" "$doc"
  return 0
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

# phases_word <plan file|-> <in plan mode 0|1> <done> <total|-> -> session_bucket's <phases> word. A plan the pane
# recorded that does not exist (every account shares ~/.claude/plans, claude-acct) is not a session with no plan:
# its phases are unknown, so it is never read as finished (ar-2368). In plan mode, though, the pane names the plan
# path before Claude writes it: no file yet is no plan, not missing (ar-3918).
phases_word() {
  if [ "$1" = - ] || { [ "$2" = 1 ] && [ ! -f "$1" ]; }; then echo -
  elif [ ! -f "$1" ]; then echo missing
  elif [ "$4" = - ]; then echo none
  else echo "$3/$4"; fi
}

# session_bucket <status> <plan: 1 when status is waiting on an ExitPlanMode approval, else 0> <asks> <heavy 0|1> <idle_min> <git 0|1> \
#                <dirty> <ahead> <pr#|-> <pr_state|-> <ci PASS|FAIL|NOSTART|PENDING|NONE|-> <head_in_pr 0|1> \
#                <main_red: workflows this session's merged PR is a suspect for, or -> \
#                <phases: - (no plan file) | missing (a recorded plan file that is nowhere) | none (no checklist) | done/total> <next phase|-> \
#                <conflicts: yes|no|- (merging the default branch in would conflict)> \
#                <open job: gate|queue|test|build|checkout|agent|human|jobs|none|hung|wait|ended|- (agent-panel's open_job, or a live gate/test/build process in the worktree or under its claude: live_wait; hung: self_wait, a shell waiting on itself; wait: self_wait, a tail --pid on another process or a gh event listen; ended: watched_gate, a pgrep loop on a gate that no longer runs; - unknown)> \
#                <dirty names: the first dirty paths, shown beside the count, or -> \
#                <landed: this session's own PRs ("#N,#M") when its transcript names a merged one,
#                 none open and every state known (a closed one was replaced or dropped), else
#                 the merged PR its done queue item recorded (a landing train's), or -;
#                 a session in the main checkout lands from worktrees, so its branch never has
#                 a PR of its own>
#                <item: the queue item this session worked, by its sessions: or session:, as
#                 own:<slug>[,<slug>...] while one runs here, moved:<slug> (<where>) once it is done,
#                 requeued or running in another session, here:<slug> waiting here,
#                 review:<slug> pr <n|-> parked here in review (<n>, the item's PR, is handed off),
#                 handed:<slug> pr <n> when another open item names the open PR in its pr: or is its land step (handed_item), handed:row:<id> pr <n>
#                 when the item was returned to its gated board row and the row names the PR (handed back), or ->
#                [<landing wait: "train #T", the open landing train the OPEN PR rides (train_of), "the landing queue" (queued_in),
#                 "slot holder #H", the PR whose slot refused it (slot_refuser), "lapsed train #T" when nothing lands
#                 that train (train_lapse), the item's validate wait or "failed <validate slug>" (pr_wait), or ->]
#                [<cron: yes when a recurring cron the session scheduled is still live (wake_facts), or ->]
#                [<merged PRs: work_blockers' 23rd, - here>]
#                [<carried: the live items its own running items filed (carried_by) and the open PRs they record (item_open_prs, "<repo>#<n>"), comma-separated, or ->]
#                [<detached: an idle session's gate, test or queue process (detached_gate) runs detached: the session's next
#                 wake-up (wake_facts' wake, not tied to the gate's end), none when it has none, or - when no such process runs>]
#                [<landers: its own running items own_parked_pr stamped pr_owner: land (item_landers), comma-separated, or ->]
#   -> "BUCKET reason"
# <git> is 1 in a repo, 0 outside one, gone when the cwd itself no longer exists (a reaped worktree).
# Who must act decides before whether the session is active: an ask waits on the human, and
# a PR that is otherwise ready but cannot merge wastes the wait, however busy the session is.
# Ready is green checks, or no checks and the session idle. A conflict on a red or running PR
# only rides along in the reason of its other bucket: resolving it before the PR is ready
# invites the next conflict and a fresh gate. On 2026-11-02 main's submodule pin moved
# several times and ~30 open PRs drew 55 conflict nudges in 6h, most of them not ready.
session_bucket() { bucket_store bucket "$@"; }

# The classifier is fleet-sessions' `store` bucket ops (src/sessions/bucket.rs), over session_bucket's arguments:
# session_finished <session_bucket's arguments> -> exit 0 when the work half of DONE holds; work_blockers <open ask ids,
# comma-separated> <session_bucket's arguments> -> every reason it does not, "; "-separated; handed_off <item> <pr>
# <dirty> <in_pr> [<job>] -> exit 0 when the open PR is another item's and nothing here is outside it; canary_open
# <item> -> the slug of a canary item still running for this session, else nothing.
bucket_store() {
  local op="$1"; shift
  sess_store "$op" --idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" \
    --ended "$ENDED_REASON" --canary "${CANARY_SLUG_RE:-}" -- "$@"
}
session_finished() { bucket_store finished "$@"; }
work_blockers() { bucket_store blockers "$@"; }
handed_off() { bucket_store handed-off "$@"; }
canary_open() { bucket_store canary-open "$1"; }

# The gate, wait, wake and handoff reads are fleet-sessions' `store` ops (src/sessions/waits.rs, tasks.rs, wakes.rs and
# handoffs.rs document each); these wrappers pass this pass's settings.
# proc_lines <cwd> [<claude pid>] [<worker wait>] -> wp_procs' pick from this pass's snapshot (collect sets PROC_SNAP, so a
# pass reads /proc once), the processes the store's live-wait and queue-procs read; nothing for a worker's row, whose
# procs come in <worker wait>. Callers capture it before the store starts: a live read in a pipe could list the store.
proc_lines() { [ -n "${3:-}" ] || wp_procs "${PROC_SNAP:-}" "$1" "${2:-0}"; }
# live_wait <cwd> [<claude pid>] [<worker wait>] -> queue, gate, test, build or checkout when such a process runs, else nothing.
live_wait() { local p; p="$(proc_lines "$@")"; sess_store live-wait --gates "$FLEET_QUEUE_GATES" --conf "$FLEET_TIME_USE_CONF" --wait "${3:-}" <<<"$p"; }
# watched_gate <transcript> [<cwd>] -> queue or ended for an open pgrep loop on a FLEET_QUEUE_GATES gate, else nothing.
watched_gate() { sess_store watched-gate --gates "$FLEET_QUEUE_GATES" --cwd "${2:-}" -- "${1:--}"; }
# self_wait <claude pid> -> hung or wait for a tail --pid or gh event listen under that claude, else nothing.
self_wait() { sess_store self-wait -- "${1:-0}"; }
# open_tasks <transcript> -> "<tool_use id><TAB><output file>" of each open background Bash task.
open_tasks() { sess_store open-tasks -- "${1:--}"; }
# open_outputs <transcript> -> the output file of each open background task that runs a time-use.conf gate or test.
open_outputs() { sess_store open-outputs --conf "$FLEET_TIME_USE_CONF" -- "${1:--}"; }
# resume_killed_gate <transcript> -> "<kind> <text>\t<minute>" when a resume killed a background gate or test.
resume_killed_gate() { sess_store resume-killed-gate --conf "$FLEET_TIME_USE_CONF" -- "${1:--}"; }
# pending_wakes <transcript> <claude start epoch|-> <now epoch> -> "<kind>\t<id>\t<at epoch|->" of each live wake, soonest first.
pending_wakes() { sess_store pending-wakes -- "${1:--}" "${2:--}" "${3:-}"; }
# wake_phrase: pending_wakes lines on stdin -> the soonest in words, or nothing.
wake_phrase() { sess_store wake-phrase; }
# wake_facts <transcript> <claude start epoch|-> <now epoch> <idle min> <phases> <done> <total> <phase queue> -> "<wake|->\t<cron yes|->".
wake_facts() { sess_store wake-facts --idle-min "$FLEET_IDLE_MIN" -- "${1:--}" "${2:--}" "${3:-}" "${4:-0}" "${5:--}" "${6:-0}" "${7:-0}" "${8:--}"; }
# carried_by <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> -> the live items its own running items filed, or -.
carried_by() { sess_store carried-by -- "$2" "$3" "$4" <<<"$1"; }
# item_landers <queue lines: q_row> <own item slugs, comma list> -> those running items stamped pr_owner: land, or -.
item_landers() { sess_store item-landers -- "$2" <<<"$1"; }

# The PR facts per session. The reads are the Rust core's (src/sessions/: fills.rs the PR store and its fills,
# own_prs.rs the PRs a session or its items hold, handed.rs the handed-on reads, runs.rs the run ledger, landing.rs
# and prs.rs the landing reads), each with its whys there; these wrappers keep the names collect and the tests call.

# pass_store <op> <args...>: a pass read with the pass's caches and settings (src/sessions/pass.rs).
pass_store() {
  local op="$1"; shift
  sess_store "$op" --cache "${CACHE:-}" --main-cache "${MAIN_CACHE:-}" --shard "${ROW_SHARD:-}" --sync "$SCHEDULES_SYNC" \
    --close-self "${CLOSE_SELF:-}" --gate-workflows "$FLEET_GATE_WORKFLOWS" --gate-steps "$FLEET_GATE_LINE_STEPS" \
    --train-branch "$FLEET_TRAIN_BRANCH" --slot-label "$FLEET_SLOT_LABEL" --queue-label "$FLEET_QUEUE_LABEL" \
    --urgent-label "$FLEET_URGENT_LABEL" --ci-lib "$SESSIONS_BIN/../lib/pr-ci.sh" \
    --so-lib "$SESSIONS_BIN/../lib/session-outcomes.sh" --map "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" \
    --merge-lib "$SESSIONS_BIN/../lib/agent-merge-proof.sh" --panel-lib "$SESSIONS_BIN/../lib/fleet-worker-panel.sh" \
    --ttl "$FLEET_MAIN_TTL" --base-ttl "$FLEET_BASE_TTL" --idle-min "$FLEET_GREEN_IDLE_MIN" \
    --gated-re "${BOARD_GATED_RE:?plan-phases.sh is not sourced}" -- "$@"
}

# FLEET_GREEN_IDLE_MIN: minutes a green PR out of the merge queue may sit untouched and still carry its item (item_open_prs).
: "${FLEET_GREEN_IDLE_MIN:=240}"   # mechanism: a landing touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any live one
[[ "$FLEET_GREEN_IDLE_MIN" =~ ^[0-9]+$ ]] || FLEET_GREEN_IDLE_MIN=240

# prs_key <dir> -> the pass cache file of <dir>'s PRs (prs_for, train_of, queued_in, landing_of). It names the
# forge remote as well as origin: clones of one origin URL may not land on one forge.
prs_key() {
  local slug
  slug="$(repo_slug "$1")" || return 1
  printf '%s\n' "$CACHE/${slug}_$(canonical_remote "$1")"
}

# repo_prs <store key> -> the store's PR list of that repo with checks, read once a pass; its exit code is the store's
# (3 for a repo it does not list). The read: fills.rs repo_prs.
repo_prs() { pass_store repo-prs -- "$1"; }

# prs_prefetch: every repo's PR list in one store read, so a pass makes one call, not one per repo (fills.rs).
prs_prefetch() { pass_store prs-prefetch; }

# prs_fill <dir> <key>: fill <key> (prs_key) and the store files beside it once a pass, printing nothing; a failed
# read blinds the row (fills.rs prs_fill). A filled key skips the call.
prs_fill() {
  if [ -e "$2" ] && [ ! -e "$2.failed" ]; then return 0; fi
  pass_store prs-fill -- "$1" "$2"
}

# prs_for <dir> -> the PR store rows of <dir>'s repo (the rows prs_fill writes to its key), or nothing.
prs_for() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  cat "$key"
}

# train_of <dir> <pr> <head oid> -> the number of the open landing train (FLEET_TRAIN_BRANCH) that names PR
# #<pr> and whose head holds <head oid>, or nothing. The read: prs.rs train_of.
train_of() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  sess_store train-of --key "$key" --dir "$1" "$2" "$3"
}

# train_lapse <wait_on> <land_wait> <host> <queue gate minutes> <open job> <dir> -> <wait_on>, or "lapsed <wait_on>" for
# a train wait with no gate of the session's own and nobody landing the train (ar-5089). The read: landing.rs train_lapse.
train_lapse() {
  [[ "$1" == "train #"* ]] || { printf '%s\n' "$1"; return 0; }
  local key=""
  key="$(prs_key "$6" 2>/dev/null)" || key=""
  sess_store train-lapse --key "$key" --drivers "$FLEET_TRAIN_DRIVERS" -- "$@"
}

# queued_in <dir> <pr> -> true when PR #<pr> of <dir>'s repo carries FLEET_QUEUE_LABEL in the PR store.
queued_in() {
  local key
  key="$(prs_key "$1")" || return 1
  prs_fill "$1" "$key"
  sess_store queued-in --key "$key" "$2"
}

# merge_queued <dir> <pr> -> true when PR #<pr> of <dir>'s repo sat in GitHub's merge queue at the PR store's last sync.
merge_queued() {
  local key
  key="$(prs_key "$1")" || return 1
  prs_fill "$1" "$key"
  sess_store merge-queued --key "$key" "$2"
}

# landing_of <dir> <repo|-> -> "<depth>\t<slot>" of the landing line a gate waits in, each "-" when the store cannot say;
# <repo> when the gate lands in a repo other than the checkout's (ar-10111). The read: fills.rs landing_of.
landing_of() { pass_store landing-of -- "$1" "${2:--}"; }

# queue_place <dir> <pr> -> where PR #<pr> stands for the landing slot. The read: prs.rs queue_place.
queue_place() {
  local key
  key="$(prs_key "$1")" && prs_fill "$1" "$key"
  sess_store queue-place --key "$key" "$2"
}

# board_feed -> `notes board --json`, read once a pass ($CACHE/board.json); empty when the board cannot be read.
board_feed() { pass_store board-feed; }

# gated_row_owner <project:id> <owner/repo, lowercased> <pr> -> row:<id> when that board row is open, waits on a gate
# (BOARD_GATED_RE) and names the PR, else nothing (ar-8167). The read: handed.rs gated_row_owner.
gated_row_owner() { pass_store gated-row-owner -- "${1:-}" "${2:-}" "${3:-}"; }

# pr_item <dir> <pr> -> the slug on the first `Item:` line of PR #<pr>'s body, as the PR store reads it, or "-" (ar-8844).
pr_item() {
  local key
  if [ "$2" != - ] && key="$(prs_key "$1")"; then
    prs_fill "$1" "$key"
    sess_store pr-item --key "$key" "$2"
  else echo -; fi
}

# critical_of <wait_on> <item row> <dir> <pr> -> "<rows> TAB <place>", or "- TAB -": the board rows a PR held by the
# landing slot keeps waiting (ar-3761). The read: landing.rs critical_of, over the pass's one board read.
critical_of() {
  { [ -z "$1" ] || [ "$2" = - ]; } && { printf -- '-\t-\n'; return 0; }
  local key=""
  key="$(prs_key "$3")" || key=""   # a set land_wait means pr_wait filled this store this pass
  sess_store critical-of --cache "$CACHE" --key "$key" -- "$1" "$2" "$4"
}

# runs_all <dir> -> the file holding every branch's runs of the repo <dir> lands on, filled once a pass; rc 1 for no origin.
runs_all() { pass_store runs-all "$@"; }

# branch_runs <dir> <branch> -> <branch>'s main_runs in the repo <dir> lands on: rc 1 (row blind) for a ledger that
# cannot answer for the repo, rc 4 for one down for every repo. The read: runs.rs branch_runs.
branch_runs() { pass_store branch-runs "$@"; }

# gate_ci <dir> <PR head branch> <head_oid> <ci> [<red job ids>] [<shell job>] -> <ci> with the branch's dispatched
# gate runs folded in. The read: runs.rs gate_ci.
gate_ci() { pass_store gate-ci "$@"; }

# open_pr_ci <dir> <PR head branch> <pr> <head oid> <store ci> <red job ids> <shell job> [<chain>] -> an open PR's ci,
# with the slot holder that refused it in <prs_key>.refused for pr_wait. The read: runs.rs open_pr_ci.
open_pr_ci() { pass_store open-pr-ci "$@"; }

# pr_made_here <dir> <N> <branch> <session_prs JSON> <transcript> <plan|-> [<other plans>] -> true when this session
# made PR #N of <dir>'s repo (ar-492). The read: proof.rs.
pr_made_here() { sess_store pr-made-here -- "$@"; }

# landed_named <"#N,#M" | -> <plan files...> -> the PRs of that list that a plan's ## Phases section names, else -.
landed_named() { sess_store landed-named -- "$@"; }

# sibling_pr <dir> <session_prs JSON> -> "repo \t number \t ci \t head_oid" for the last OPEN PR this session opened in
# a repo other than <dir>'s, or nothing (ar-349). The read: own_prs.rs sibling_pr.
sibling_pr() { pass_store sibling-pr -- "$1" "$2"; }

# pr_states <owner/repo or host/owner/repo> -> the repo's PRs as a JSON array of {number, state, mergedAt}; rc 1 for a
# repo the store cannot answer for. The read: own_prs.rs pr_states.
pr_states() { pass_store pr-states -- "$1"; }

# inflight_done: the done items of this pass whose recorded PRs include one still OPEN, one JSON line each, read once
# a run (ar-1429). The read: own_prs.rs inflight_done.
inflight_done() { pass_store inflight-done; }

# merged_prs <session_prs json> -> "#7,#9" for the PRs that merged, "-" for none (work_blockers' 23rd argument).
merged_prs() { sess_store merged-prs <<<"$1"; }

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

# prs_cell: session_prs output on stdin -> "<merged>/<total>", with a ? while any state is unknown, or - with no PRs.
prs_cell() { sess_store prs-cell; }

# refused_wait <dir> <pr> -> the slot holder open_pr_ci found PR #<pr> waiting on this pass, or nothing.
refused_wait() {
  local key
  key="$(prs_key "$1")" || return 0
  [ -f "$key.refused" ] || return 0
  sess_store refused-wait --key "$key" "$2"
}

# pr_not_here <host> <state> <queue lines: q_row> <item slugs, comma list|-> <pr_made_here's arguments...> -> true when
# the row's branch PR is not this session's work (ar-5260). The read: landing.rs pr_not_here.
pr_not_here() { sess_store pr-not-here -- "$1" "$2" "$4" "${@:5}" <<<"$3"; }

# pr_wait <git> <pr state> <sibling repo> <clone> <ci> <pr> <head oid> <chain> [<queue lines: q_row> <item slugs> <base
# health>] -> two lines: the landing-slot wait, then the wait the bucket reads (empty when none). The read: landing.rs
# pr_wait. An open PR here was read by pr_of_head or pr_holding_head, so its fill is a pass-cache hit.
pr_wait() {
  [ "$1" = 1 ] && [ "$2" = OPEN ] && [ "$3" = - ] || { printf '\n\n'; return 0; }
  local key=""
  if [ "$4" != - ] && key="$(prs_key "$4")"; then prs_fill "$4" "$key"; fi
  sess_store pr-wait --key "$key" --queue-label "$FLEET_QUEUE_LABEL" --cache "${CACHE:-}" --main-cache "$MAIN_CACHE" \
    --ttl "$FLEET_BASE_TTL" --lib "$SESSIONS_BIN/../lib/agent-merge-proof.sh" -- "${@:1:8}" "${10:--}" "${11:--}" <<<"${9:-}"
}

# handed_item <item_of's answer> <its relation> <pr state> <queue lines: q_row> <clone|-> <sibling repo|-> <pr> <dirty>
# <in_pr> <job> <session id> <server:tmux session> [<the item's board row, project:id|->] -> handed:<slug> pr <n> or
# handed:row:<id> pr <n> when an open item or the item's gated board row owns the open PR, else the answer
# (ar-5184, ar-9523, ar-8167). The read: handed.rs handed_item.
handed_item() {
  pass_store handed-item -- "$1" "$2" "$3" "${5:-}" "${6:-}" "${7:-}" "${8:-}" "${9:-}" "${10:-}" "${11:-}" "${12:-}" \
    "${13:--}" <<<"$4"
}

# pr_owner <queue lines: q_row> <clone|-> <sibling repo|-> <pr> [<session id> <server:tmux session> [<fields: pr, '' for
# none> [<own slugs, comma list|->]]] -> the slug of the first open item whose pr: lists the PR or that is a land step
# of it, else nothing. The read: handed.rs pr_owner.
pr_owner() { sess_store pr-owner --fields "${7-pr}" -- "${2:--}" "${3:--}" "${4:-}" "${8:--}" "${5:-}" "${6:-}" <<<"$1"; }

# superseded_here <queue lines: q_row> <slug> <clone> <ahead paths> <head epoch> -> exit 0 when the item that moved on
# from this session landed the work this branch only drafts (ar-5157). The read: handed.rs superseded_here.
superseded_here() { pass_store superseded-here -- "$2" "$3" "$4" "${5:-}" <<<"$1"; }

# handed_on <host|-> <queue lines: q_row> <slug> <cwd> <clone|-> <worker row> -> exit 0 when a clean, PR-less branch
# whose item moved on holds nothing to land (ar-2777, ar-5157). The read: handed.rs handed_on.
handed_on() { pass_store handed-on -- "$1" "$3" "$4" "$5" "$6" <<<"$2"; }

# item_open_prs <queue lines: q_row> <own item slugs, comma list> -> the comma list of "<repo>#<n>" of the open PRs,
# CI not red, recorded on those running items, or - (ar-3580, ar-9777). The read: own_prs.rs item_open_prs.
item_open_prs() { pass_store item-open-prs -- "$2" <<<"$1"; }

# session_carried <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> <own item slugs> -> what
# carries the session's own running items (carried_by, item_open_prs), one comma list, or -. The read: own_prs.rs.
session_carried() { pass_store session-carried -- "$2" "$3" "$4" "$5" <<<"$1"; }
