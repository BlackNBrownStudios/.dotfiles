# shellcheck shell=bash
# fleet-sessions lib/prs.sh: PR and CI facts per session: the PR store and its refresh, merge trains and queues, gate CI and refused slots, PR waits and holds, and the sessions' PR cells.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# prs_key <dir> -> the pass cache file of <dir>'s PRs (prs_for, train_of, queued_in, landing_of). It names the
# forge remote as well as origin: clones of one origin URL may not land on one forge.
prs_key() {
  local slug
  slug="$(repo_slug "$1")" || return 1
  printf '%s\n' "$CACHE/${slug}_$(canonical_remote "$1")"
}

# store_refresh <store key>: close --self only. The store is polled every 10 minutes, so a PR merged since the
# last poll still reads OPEN with its CI running, and holds a session that landed it (hc-658, tc-24: Forgejo
# PRs read "open, CI PENDING" after agent-land). Ask the store to read the forge now, as agent-land does after
# a merge, but --wait: a poll mid-read holds the store lock, and its read is the answer wanted. Once a pass per
# repo (case-blind). A repo the store does not list (rc 3) is no fault; any other failure leaves the store stale,
# so every row on that repo is blind (close keeps), never a stale OPEN taken as fact.
store_refresh() {
  [ -n "${CLOSE_SELF:-}" ] || return 0
  local key="${1//\//_}" f out rc=0
  f="$CACHE/refreshed_${key,,}"
  if [ ! -e "$f" ]; then
    : > "$f"
    out="$("$SCHEDULES_SYNC" sync-prs --wait "$1" 2>&1)" || rc=$?
    [ "$rc" = 0 ] || [ "$rc" = 3 ] || { : > "$f.failed"; unreadable "PR store refresh ($1): ${out##*$'\n'}"; }
  fi
  [ ! -e "$f.failed" ] || blind_row
}

# repo_prs <store key> -> the repo's PR store rows, JSON, with checks: the one `prs --checks` read per repo per pass
# ($CACHE, case-blind), which prs_for, pr_states and item_open_prs all take their columns from. It asks the store to
# catch up first (store_refresh, a no-op outside close --self). rc as pr_store: 1 unreadable, 3 not listed.
repo_prs() {
  local key="${1//\//_}" f rc
  f="$CACHE/prsraw_${key,,}"
  store_refresh "$1"
  pass_fill "$f.rc" repo_prs_fill "$1" "$f"
  rc="$(<"$f.rc")"
  [ "$rc" -ne 0 ] || cat "$f"
  return "$rc"
}

# repo_prs_fill <store key> <file>: repo_prs's read into <file>, under pass_fill of <file>.rc, which gets its rc.
repo_prs_fill() {
  local rc=0
  pr_store "$1" --checks > "$2" 2>/dev/null || rc=$?
  echo "$rc"
}

# prs_prefetch: the pass's PR reads in one: `prs all --checks --by-repo` reads the run ledger and the job archive once for
# every repo, then each repo's rows land in the file repo_prs reads ($CACHE/prsraw_<key>, rc 0), where a `prs --checks` per
# repo read both files again (11.8 of the 12.2 s of a per-repo `all`, now 1.1 s, ar-7952). A repo the answer lacks (stale, or not listed) is
# left for repo_prs's own read, which names its rc, and so is every repo of a close --self pass: its store_refresh asks the
# store to catch up before the read, which a prefetch ahead of it would skip.
prs_prefetch() {
  [ -z "${CLOSE_SELF:-}" ] || return 0
  local f="$CACHE/prsall" name rows
  "$SCHEDULES_SYNC" prs all --checks --by-repo > "$f" 2>/dev/null || [ -s "$f" ] || { rm -f "$f"; return 0; }
  # A file, not a pipe: read buffers a file, and takes a pipe a byte at a time (rows are megabytes).
  jq -r 'select(type == "object") | to_entries[] | .key, (.value | tojson)' "$f" > "$f.lines" 2>/dev/null || { rm -f "$f" "$f.lines"; return 0; }
  while IFS= read -r name && IFS= read -r rows; do
    name="${name//\//_}"
    printf '%s\n' "$rows" > "$CACHE/prsraw_${name,,}"
    printf '0\n' > "$CACHE/prsraw_${name,,}.rc"
  done < "$f.lines"
  rm -f "$f" "$f.lines"
}

# PRs for one repo, cached per pass: "branch \t number \t state \t ci \t head_oid \t red job ids", newest first,
# from the PR store (`schedules-sync prs --checks`, unreadable once 30 minutes stale): ci is the run ledger's
# reading of the head commit, red the job archive's failed job ids (- for none it has yet). The repo is
# the one the checkout lands on (so_checkout_store_key): a clone on a Forgejo host (so_forgejo_hosts: the submodule
# External/asset-library) or a Forgejo-canonical one (home-config, whose origin is the GitHub mirror with
# no PRs) reads host/owner/repo, under the store's host when its remote is on an alias of it (the public ROOT_URL
# host, ar-2786). Read off origin, home-config's merged PRs were never found, and a branch
# whose files master rewrote after the merge read "no PR" (ar-2587).
# One the store does not list has no PRs, never an unreadable source (ar-1116 named it every pass), as
# has a mirror-only clone of a Forgejo-canonical repo, and a clone whose origin is on a host that is
# neither GitHub nor a listed Forgejo (~/.agent on forge-primary, backup-only: every session that wrote
# a lesson read "could not read PR store" and never closed itself). Any other GitHub repo it does not
# list is unreadable (`schedules-sync repos` is the list).
prs_for() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  cat "$key"
}

# prs_fill <dir> <key>: fill prs_for's pass cache <key> (prs_key) and its files beside it, and print nothing, for
# a caller that reads <key> or a file beside it itself: a `prs_for > /dev/null` read the whole PR table to drop it.
prs_fill() {
  pass_fill "$2" prs_for_fill "$1" "$2"
  [ ! -f "$2.failed" ] || blind_row
}

# prs_for_fill <dir> <key>: prs_for's rows, under pass_fill, with its trains, queue, slot, merge queue, items and failed files beside <key>.
prs_for_fill() {
  local repo
  repo="$(so_checkout_store_key "$1" 2>/dev/null)" || return 0
  prs_store_fill "$repo" "$2" "$1"
}

# prs_store_fill <store key> <key> [<dir>]: prs_for_fill's rows and files for the repo the store lists as <store key>.
# <dir> is a checkout of it, which may say a repo the store does not list is no fault.
prs_store_fill() {
  local repo="$1" key="$2" dir="${3:-}" out rows rc=0
  out="$(repo_prs "$repo")" || rc=$?
  if [ "$rc" = 0 ] && rows="$(jq -r '.[] | [.branch // "-", .number, .state, .ci, .head_sha // "-", .red] | @tsv' \
       <<<"$out" 2>/dev/null)"; then
    [ -z "$rows" ] || printf '%s\n' "$rows"
    # The open trains (train_of), "number \t head \t member numbers": the title is the store's, the body is not.
    [ -z "$FLEET_TRAIN_BRANCH" ] || jq -r --arg p "$FLEET_TRAIN_BRANCH" '.[] | select(.state == "OPEN" and ((.branch // "") | startswith($p)))
        | [.number, .head_sha // "-", ([(.title // "") | scan("#([0-9]+)")[0]] | join(" "))] | @tsv' \
        <<<"$out" > "$key.trains" 2>/dev/null || { : > "$key.trains"; unreadable "PR store trains ($repo)"; }
    # The open PRs waiting their landing turn (queued_in), one number a line, in gate-line.py's seating order as
    # near as the store says: urgent first, then by PR number (it orders by claim time, which the store lacks).
    # The slot holders (queue_place) beside them.
    [ -z "$FLEET_QUEUE_LABEL" ] || jq -r --arg l "$FLEET_QUEUE_LABEL" --arg u "$FLEET_URGENT_LABEL" '[.[] | select(.state == "OPEN" and ((.labels // []) | index($l)))]
        | sort_by(((.labels // []) | ($u != "" and index($u) != null) | not), .number)[] | .number' \
        <<<"$out" > "$key.queued" 2>/dev/null || { : > "$key.queued"; unreadable "PR store labels ($repo)"; }
    [ -z "$FLEET_SLOT_LABEL" ] || jq -r --arg l "$FLEET_SLOT_LABEL" '.[] | select(.state == "OPEN" and ((.labels // []) | index($l))) | .number' \
        <<<"$out" > "$key.slot" 2>/dev/null || { : > "$key.slot"; unreadable "PR store labels ($repo)"; }
    # The open PRs in GitHub's merge queue at the store's last sync (merge_queued), one number a line.
    jq -r '.[] | select(.state == "OPEN" and .merge_queue == true) | .number' \
        <<<"$out" > "$key.mq" 2>/dev/null || { : > "$key.mq"; unreadable "PR store merge queue ($repo)"; }
    # Each open PR's first body `Item:` slug (the store's `items`), "number \t slug": the one gate-line.py seats a PR by (pr_item).
    jq -r '.[] | select(.state == "OPEN" and ((.items // []) | length) > 0) | [.number, .items[0]] | @tsv' \
        <<<"$out" > "$key.items" 2>/dev/null || { : > "$key.items"; unreadable "PR store items ($repo)"; }
  # With no <dir> (landing_of) a failed read leaves the counts unknown and names nothing unreadable: they only
  # describe a wait, and an unreadable PR store blocks a held session's close (held_pr_now_read).
  elif [ -z "$dir" ]; then :
  elif [ "$rc" = 3 ] && { [[ "$repo" == */*/* ]] || forge_canonical "$dir" || ! origin_on_github "$dir"; }; then :
  else : > "$key.failed"; unreadable "PR store ($repo)"; fi
}

# train_of <dir> <pr> <head oid> -> the number of the open landing train (FLEET_TRAIN_BRANCH) that names PR
# #<pr> and whose head holds <head oid>, or nothing. A member's head is merged into the train, so a head pushed
# since the train was built is not on it: that PR is its session's again. A train head this clone lacks holds nothing.
# `store train-of` reads the store's files (src/sessions/prs.rs); prs_for fills them.
train_of() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  sess_store train-of --key "$key" --dir "$1" "$2" "$3"
}

# train_landing <dir> <train number>: true when something lands open train #<n> of <dir>'s repo: its own CI is not
# finished in the PR store (PENDING is its gate, NOSTART a billing wait, unknown a train its gate has not reported on
# yet), or the pid train.py land recorded for it (FLEET_TRAIN_DRIVERS, train.py driver_file: gate-line's CACHE_DIR,
# sha1 of `git config remote.origin.url`) is alive and still a train.py (a recycled pid is not). A member's
# gate-and-land exits 7 by design while another process gates or lands its train, so that wait is no stall; a
# finished train nobody lands is (ar-5089), and the member's gate-and-land lands or leaves it (train.py adopt).
train_landing() {
  local key url pid
  key="$(prs_key "$1")" || return 1
  case "$(awk -F'\t' -v n="$2" '$2 == n { print $4; exit }' "$key" 2>/dev/null)" in PASS | FAIL) ;; *) return 0 ;; esac
  url="$(git -C "$1" config remote.origin.url 2>/dev/null)" && [ -n "$url" ] || return 1
  pid="$(cat "$FLEET_TRAIN_DRIVERS/driver-$(printf %s "$url" | sha1sum | cut -c1-10)-$2" 2>/dev/null)" || return 1
  [[ "$pid" =~ ^[0-9]+$ ]] && grep -qaF train.py "/proc/$pid/cmdline" 2>/dev/null
}

# train_lapse <wait_on> <land_wait> <host> <queue gate minutes> <open job> <dir> -> <wait_on>, or "lapsed <wait_on>" for
# a train wait with no gate of the session's own and nobody landing the train (train_landing): its gate-and-land
# exited and the train sits, so the session restarts it (ar-5089). Any live gate, test or build of its own keeps the
# wait. A host row's processes and train.py's lander are not readable here, so it keeps the wait too.
train_lapse() {
  if [[ "$1" == "train #"* ]] && [ "$1" = "$2" ] && [ "$3" = - ] && [ "$4" = - ] \
     && ! [[ "$5" =~ ^(queue|gate|test|build)$ ]] && ! train_landing "$6" "${1#train #}"; then
    printf 'lapsed %s\n' "$1"
  else printf '%s\n' "$1"; fi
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
  [ -f "$key.mq" ] && grep -qxF "$2" "$key.mq"
}

# landing_of <dir> <repo|-> -> "<depth>\t<slot>" of the landing line a gate waits in: how many open PRs carry
# FLEET_QUEUE_LABEL in the PR store, and the PRs holding FLEET_SLOT_LABEL, comma-joined; each "-" when the store
# cannot say. The repo is <repo> (queue_wait_of's: the gate lands in a repo other than the session's checkout), read by
# its store key, else <dir>'s. Why: unity-core sessions landing unity-core-playground PRs from their own worktrees read
# "0 PRs in the landing queue", unity-core's, while playground had #3978 in the slot and 2 queued (ar-10111).
landing_of() {
  local key d s
  if [ "${2:--}" != - ]; then
    # No blind_row on a failed read: the counts only describe the wait (prs_store_fill with no <dir>).
    key="${2//\//_}"; key="$CACHE/gate_${key,,}"
    pass_fill "$key" prs_store_fill "$2" "$key"
  else
    key="$(prs_key "$1")" || { printf -- '-\t-\n'; return 0; }
    prs_fill "$1" "$key"
  fi
  d="$(sess_store queue-depth --key "$key")"
  s="$(paste -sd, "$key.slot" 2>/dev/null)"
  printf '%s\t%s\n' "${d:--}" "${s:--}"
}

# queue_place <dir> <pr> -> where PR #<pr> stands for the landing slot: "holds the landing slot" (FLEET_SLOT_LABEL),
# "about <k> of <n> in the landing queue" (its line in queued_in's order, approximate: gate-line.py seats by claim time), or "waiting its landing turn" when the store
# says neither.
queue_place() {
  local key
  key="$(prs_key "$1")" && prs_fill "$1" "$key"
  sess_store queue-place --key "$key" "$2"
}

# board_read: `notes board --json`, its stderr dropped (a board it cannot read is an empty one).
board_read() { notes board --json 2>/dev/null; }

# board_feed -> `notes board --json`, read once a pass ($CACHE/board.json); empty when the board cannot be read.
board_feed() {
  pass_fill "$CACHE/board.json" board_read
  cat "$CACHE/board.json"
}

# gated_row_owner <project:id> <owner/repo, lowercased> <pr> -> row:<id> when that board row is open, waits on a gate
# (BOARD_GATED_JQ) and names the PR in its text or details, as <owner/repo>#<pr>, <repo>#<pr> or its .../<owner/repo>/pull/<pr>
# URL; else nothing. handed_item asks it only for the row a session's item was returned to: agent-queue return --gate
# un-starts the row behind its gate, and a row that names the PR owns it until a run of it lands the PR. A row gated
# pr/<owner>/<repo>/<pr> waits on that PR, so it owns nothing. One board read a pass (board_feed). Why: agent-20 handed
# unity-core#1271 back to row db-527 behind at/2026-12-04/0600 and read keep forever (ar-8167).
gated_row_owner() {
  [[ "${1:-}" == *:* && "${2:-}" == */* && "${3:-}" =~ ^[0-9]+$ ]] || return 0
  board_feed | jq -r --arg p "${1%%:*}" --arg id "${1#*:}" --arg r "$2" --arg n "$3" "${BOARD_GATED_JQ:?plan-phases.sh is not sourced}"'
    ($r | gsub("\\."; "\\.")) as $e | ($e | sub("^[^/]*/"; "")) as $b
    | "(^|[^a-z0-9_./-])(\($e)|\($b))#\($n)([^0-9]|$)|/\($e)/pulls?/\($n)([^0-9]|$)" as $re
    | first(.rows[]? | select(.project == $p and .id == $id and .state == "open" and gated and (any(.tags[]?; . == "pr/\($r)/\($n)") | not))
      | select([.text // "", ((.details // []) | if type == "array" then join("\n") else tostring end)] | join("\n")
        | ascii_downcase | test($re)) | "row:" + .id) // empty' 2>/dev/null
}

# after_high_rows -> "<gating row id> TAB <id> TAB <priority>" of each open #high or #urgent board row gated #after/<row id>.
after_high_rows() {
  board_feed | jq -r '.rows[]? | select(.state == "open" and (.priority == "high" or .priority == "urgent"))
    | .id as $id | .priority as $p | .tags[]? | select(startswith("after/")) | [ltrimstr("after/"), $id, $p] | @tsv' 2>/dev/null
}

# critical_rows <row id> -> the open #high and #urgent board rows gated #after/<row id>, as "<id> #<priority>"
# joined by commas, or nothing: the rows a session's held PR keeps waiting, so a green PR held by the landing slot
# reads as their critical path (ar-3761: on 2026-11-19 P1 #2935 read WORKING in the slot while ucp-2712 waited 5h).
# One board read a pass (board_feed); a board it cannot read names no rows, as plan_gated_rows does.
critical_rows() {
  pass_fill "$CACHE/after_high" after_high_rows
  awk -F'\t' -v r="$1" '$1 == r { s = s (s == "" ? "" : ",") $2 " #" $3 } END { if (s != "") print s }' "$CACHE/after_high"
}

# pr_item <dir> <pr> -> the slug on the first `Item:` line of PR #<pr>'s body, as the PR store reads it (open PRs only), or "-": the item
# gate-line.py seats the PR by, so the critical line's `agent-queue bump` names it, not the session's own item, which
# can differ (ar-8844: PR #3799 said Item: ucp-4607, the line bumped ucp-3998, already urgent).
pr_item() {
  local key s=""
  if [ "$2" != - ] && key="$(prs_key "$1")"; then
    prs_fill "$1" "$key"
    [ ! -f "$key.items" ] || s="$(awk -F'\t' -v n="$2" '$1 == n { print $2; exit }' "$key.items")"
  fi
  printf '%s\n' "${s:--}"
}

# critical_of <wait_on> <item row> <dir> <pr> -> "<rows> TAB <place>", or "- TAB -": a PR held by the landing slot
# (collect's wait_on) whose item came from a board row is the critical path of the #high and #urgent rows gated
# #after/ on that row (critical_rows), and where it stands (queue_place, the train it rides, or the slot holder that
# refused it), so the shepherd
# names the wait (critical_due) instead of reading it as plain WORKING (ar-3761). One printf argument, two row columns.
critical_of() {
  local crit=- place=-
  if [ -n "$1" ] && [ "$2" != - ]; then
    crit="$(critical_rows "${2#*:}")"; crit="${crit:--}"
    if [ "$crit" != - ]; then
      case "$1" in "train #"*) place="rides $1" ;; "slot holder #"*) place="behind the $1" ;; *) place="$(queue_place "$3" "$4")" ;; esac
    fi
  fi
  printf '%s\t%s\n' "$crit" "$place"
}

# ledger_repo <dir> -> the run ledger's key of the repo <dir> lands on (forge_of): `forgejo:owner/repo` for a clone
# on a Forgejo host or a Forgejo-canonical one (home-config, whose origin is the GitHub mirror, which has no runs),
# else origin's owner/repo. so_ledger_repo builds the Forgejo name; an answer not HOST/OWNER/REPO is rc 1.
ledger_repo() {
  local f
  f="$(forge_of "$1")"
  if [ "$f" != origin ]; then so_ledger_repo "${f#* }"; else origin_repo "$1"; fi
}

# branch_runs <dir> <branch> -> <branch>'s main_runs in the repo <dir> lands on (ledger_repo): gate_ci, main_health
# and activity_line all read it, from one ledger read per repo per pass ($CACHE). A repo the ledger
# does not sync has no runs ([]); one it cannot answer for is named unreadable once, and is rc 1
# with the row blind on every read. One it cannot answer for a cause every repo shares (main_runs rc 4:
# a GitHub rate limit, no sync pass) is rc 4 on every read, its cause kept once a pass in
# $CACHE/ledger_down and named unreadable once, as "run ledger: <cause>", so a rate-limited pass shows
# one outage (ar-230). Read off origin, a Forgejo-canonical clone's mirror had no runs, so its main
# read green and its gates read none (ar-2727, follow-up of ar-2587).
branch_runs() {
  local d="$1" b="$2" all one
  all="$(runs_all "$d")" || return 1
  one="${all}_${b//\//%2F}" # %2F: feat/x and feat_x are two branches
  pass_fill "$one" branch_runs_one "$d" "$b" "$all"
  [ -s "$one" ] || { blind_row; [ -e "$all.down" ] && return 4; return 1; }
  cat "$one"
}

# runs_all <dir> -> the file holding every branch's runs of the repo <dir> lands on, filled once a pass (branch_runs, gate_line_only).
runs_all() {
  local d="$1" all slug
  slug="$(repo_slug "$d")" || return 1
  all="$CACHE/runs_${slug}_$(canonical_remote "$d")"
  pass_fill "$all" branch_runs_all "$d" "$all"
  printf '%s\n' "$all"
}

# run_setup_only <runs_all file> <run id> <attempt> -> true when the run ledger stamped that attempt of the run setup_only (it
# failed only in setup: ar-8046). A re-run is its own attempt, so an earlier attempt's setup red never covers a later real one.
# A ledger the file does not hold is not: a red is never read as setup for want of it.
run_setup_only() {
  [ -s "$1" ] && jq -e --arg id "$2" --arg at "${3:-1}" 'any(.[]; (.id | tostring) == $id and ((.attempt // 1) | tostring) == $at and .setupOnly)' "$1" >/dev/null 2>&1
}

# branch_runs_all <dir> <file>: the repo's one ledger read a pass, under pass_fill, with its .down mark beside <file>.
branch_runs_all() {
  local d="$1" why="$2.$BASHPID.why" repo out rc=0
  if repo="$(ledger_repo "$d")"; then out="$(main_runs "$repo" 2> "$why")" || rc=$?; else rc=1; fi
  case $rc in
    0) [ -z "$out" ] || printf '%s\n' "$out" ;;
    3) echo '[]' ;;
    4) : > "$2.down"
       pass_fill "$CACHE/ledger_down" ledger_down_named "$why" ;;
    *) unreadable "run ledger ($(basename "$d"))" ;;
  esac
  rm -f "$why"
}

# ledger_down_named <why file>: the first ledger outage of the pass, for $CACHE/ledger_down, named unreadable once.
ledger_down_named() {
  local l
  l="$(head -n1 "$1")"
  l="${l:-ledger down: no cause given}"
  unreadable "run ledger: ${l#ledger down: }"
  printf '%s\n' "$l"
}

# branch_runs_one <dir> <branch> <repo file>: one branch's runs of the repo's read, under pass_fill.
branch_runs_one() {
  [ -s "$3" ] || return 0
  jq -c --arg b "$2" 'map(select(.headBranch == $b))' "$3" 2>/dev/null || { unreadable "run ledger ($(basename "$1"))"; return 1; }
}

# gate_ci <dir> <PR head branch> <head_oid> <ci> [<red job ids>] [<shell job>] -> <ci> with the branch's dispatched gate runs folded in.
# A pool gate is a workflow_dispatch run, which never appears in a PR's statusCheckRollup, so a PR
# whose Checks passed read green while its gate was queued or red (#1175, #1180). Each
# FLEET_GATE_WORKFLOWS workflow's newest dispatched run on a commit the PR head holds (a reused
# slot branch's old runs are on commits it does not) counts as a check, by CI_JQ's order: running
# is PENDING, else a red is FAIL. A run decides by MAIN_STREAKS' conclusions, so a cancelled,
# skipped or stale one decides nothing, as gate-line.py passes over a cancelled one, and so does a red the
# ledger stamped setupOnly (a checkout fetch or runner hook failed, no test did: ar-8046). Whether an
# older gate still covers the head is Checks' call (gate-line.py), so an older green adds nothing.
# A workflow is its file (workflowPath), as in MAIN_STREAKS: its title follows run-name, so a newer
# green `Tests (all)` supersedes an older red `Tests (affected)` (ar-1094).
# Only a PASS or NONE can change, and a FAIL whose red jobs failed only in FLEET_GATE_LINE_STEPS, which
# a gate running on the head itself makes PENDING: that red is the gate line waiting on it (ar-82, #1692
# read CI red mid-gate). A gate still running on an older commit leaves it red: the head has none.
# <shell job> gate (the session's background shell is a gate: its open job, or live_wait) makes it PENDING
# too, unless a gate already finished red on the head: a ci-gate.sh queued for the landing slot has
# dispatched nothing yet, and Checks refuses the head until it does (ar-2366: agent-15 #2546, agent-18 #2516 and agent-68 #2483, queued behind #2559 on
# 2026-11-13, each read STALLED CI red and was nudged).
# The run list is branch_runs', and one the ledger cannot answer keeps <ci> and is named unreadable.
gate_ci() {
  local d="$1" br="$2" oid="$3" ci="$4" jobs="${5:--}" shell="${6:--}" runs wf st c sha seen="" pend=0 fail=0 pass=0 pendhead=0 failhead=0
  case "$ci" in
    PASS|NONE) ;;
    FAIL) [ "$jobs" != - ] && [ -n "$FLEET_GATE_LINE_STEPS" ] || { echo FAIL; return; } ;;
    *) echo "$ci"; return ;;
  esac
  if ! runs="$(branch_runs "$d" "$br")"; then echo "$ci"; return; fi
  while IFS=$'\t' read -r wf st c sha; do
    case $'\n'"$seen" in *$'\n'"$wf"$'\n'*) continue ;; esac
    [ "$sha" = "$oid" ] || git -C "$d" merge-base --is-ancestor "$sha" "$oid" 2>/dev/null || continue
    seen+="$wf"$'\n'
    if [ "$st" != completed ]; then pend=1; [ "$sha" = "$oid" ] && pendhead=1
    elif [ "$c" = success ]; then pass=1
    else fail=1; [ "$sha" = "$oid" ] && failhead=1; fi
  done < <(jq -r --arg gates "$FLEET_GATE_WORKFLOWS" \
             'map(select(.event == "workflow_dispatch" and (.workflowName | test($gates)) and ((.setupOnly // false) | not)
                     and (.status != "completed"
                          or ((.conclusion // "") | test("^(success|failure|timed_out|startup_failure)$")))))
                  | sort_by(.createdAt) | reverse | .[]
                  | [.workflowPath, .status, ((.conclusion // "") | if . == "" then "-" else . end), .headSha]
                  | @tsv' <<<"$runs")  # "-": IFS tab would merge an empty field into the next
  if [ "$ci" = FAIL ]; then
    if { [ "$pendhead" = 1 ] || { { [ "$shell" = gate ] || [ "$shell" = queue ]; } && [ "$failhead" = 0 ]; }; } && gate_line_only "$d" "$jobs"; then echo PENDING; else echo FAIL; fi
  elif [ "$pend" = 1 ]; then echo PENDING
  elif [ "$fail" = 1 ]; then echo FAIL
  elif [ "$pass" = 1 ]; then echo PASS
  else echo "$ci"; fi
}

# job_facts <dir> <job id> -> one line of JSON, {conclusion, run_id, run_attempt, steps: [{name, conclusion}]}, for an Actions job.
# A finished job never changes, so it is one gh call kept in MAIN_CACHE; one read serves gate_line_only and
# jobs_unstarted. Returns 1 (and marks the row blind) when gh cannot read it.
job_facts() {
  local d="$1" id="$2" file="$MAIN_CACHE/job_facts_$2" out
  if ! jq -e 'has("run_attempt")' "$file" >/dev/null 2>&1; then  # a record kept before run_id and run_attempt joined it is read again
    out="$(cd "$d" && gh api "repos/{owner}/{repo}/actions/jobs/$id" \
      -q '{conclusion, run_id, run_attempt, steps: [(.steps // [])[] | {name, conclusion}]} | tojson' 2>/dev/null)" && [ -n "$out" ] \
      || { unreadable "gh api actions/jobs/$id ($(basename "$d"))"; blind_row; return 1; }
    mkdir -p "$MAIN_CACHE"
    printf '%s\n' "$out" > "$file.$BASHPID" && mv "$file.$BASHPID" "$file"
  fi
  cat "$file"
}

# jobs_unstarted <dir> <red job ids> -> true when every red check is an Actions job that failed having run no
# steps: it never started (an Actions billing or spending-limit block, a runner outage), so no code of the
# PR's is red and a fix cannot exist (2026-11-16 private#945 read STALLED "CI red" with 0 steps on every
# job). A check that is not a job (-), a cancelled job, a job with a step, or one gh cannot read is a real red.
jobs_unstarted() {
  local id
  [ "${2:--}" != - ] || return 1
  for id in ${2//,/ }; do
    [ "$id" != - ] || return 1
    job_facts "$1" "$id" | jq -e "$CI_JQ"' job_unstarted' >/dev/null || return 1
  done
}

# gate_line_only <dir> <red job ids> -> true when each job failed only in FLEET_GATE_LINE_STEPS steps, or in a run the
# ledger stamped setup_only (every failed step a [setup] one, ar-8046), which is no code's red.
# A cancelled job, a check that is not a job (-) or one gh cannot read is a real red.
gate_line_only() {
  local id facts run all steps n
  all="$(runs_all "$1")" || all=
  for id in ${2//,/ }; do
    [ "$id" != - ] || return 1
    facts="$(job_facts "$1" "$id")" || return 1
    run="$(jq -r 'select((.conclusion // "") | test("^(failure|timed_out|startup_failure)$")) | select(.run_id != null) | "\(.run_id) \(.run_attempt // 1)"' <<<"$facts")"  # a cancelled job is no setup red
    # shellcheck disable=SC2086  # run is "<id> <attempt>", or empty
    [ -z "${run// /}" ] || ! run_setup_only "$all" $run || continue
    steps="$(jq -r '[.steps[] | select((.conclusion // "skipped") | test("^(success|skipped)$") | not) | .name]
            | if length == 0 then "-" else .[] end' <<<"$facts")" && [ -n "$steps" ] || return 1
    while IFS= read -r n; do [[ "$n" =~ $FLEET_GATE_LINE_STEPS ]] || return 1; done <<<"$steps"
  done
}

# refused_by <dir> <job id> -> the PR number a job's "landing slot: #N holds main" annotation names (gate-line.py
# slot_problem, the text its --rerun-refused matches), or nothing. A refusal found is kept in MAIN_CACHE, since a
# finished job's annotations never change; no refusal is kept for this pass only, so annotations not yet readable
# when the job turned red are read again next pass. Returns 1 (and marks the row blind) when gh cannot read them.
refused_by() {
  local file="$MAIN_CACHE/job_refused_$2" pass="$CACHE/job_refused_$2" out
  [ ! -s "$file" ] || { cat "$file"; return; }
  [ ! -f "$pass" ] || { cat "$pass"; return; }
  out="$(cd "$1" && gh api "repos/{owner}/{repo}/check-runs/$2/annotations" \
    -q 'first(.[].message | capture("^landing slot: #(?<n>[0-9]+) holds main") | .n) // ""' 2>/dev/null)" \
    || { unreadable "gh api check-runs/$2/annotations ($(basename "$1"))"; blind_row; return 1; }
  if [ -n "$out" ]; then mkdir -p "$MAIN_CACHE"; printf '%s\n' "$out" > "$file.$BASHPID" && mv "$file.$BASHPID" "$file"
  else : > "$pass"; fi
  printf '%s\n' "$out"
}

# slot_refuser <dir> <pr> <red job ids> -> the number of the open PR holding the landing slot (FLEET_SLOT_LABEL in the PR store)
# when PR #<pr>'s only red is the gate line, and each red job's annotation says that PR's slot refused it, else
# nothing (rc 1). That red is no fault of the branch: gate-line.py's --rerun-refused runs its Checks again once the
# holder lets go, so the PR waits on the holder with no gate of its own running and no landing-queue label (ar-3596:
# 2026-11-19 agent-23 ucp#2913, refused by train #2918, read STALLED CI red). A holder the store no longer shows
# holding is no wait: the red is the session's again.
slot_refuser() {
  local key red="${3:--}" id n h=""
  [ -n "$FLEET_SLOT_LABEL" ] && [ -n "$FLEET_GATE_LINE_STEPS" ] || return 1
  key="$(prs_key "$1")" || return 1
  # Cheapest first: another PR holds the slot, then the steps (job_facts), then one annotations read a job.
  [ "$red" != - ] && [ -f "$key.slot" ] && grep -vqxF "$2" "$key.slot" && gate_line_only "$1" "$red" || return 1
  for id in ${red//,/ }; do
    n="$(refused_by "$1" "$id")" && [ -n "$n" ] && [ "$n" != "$2" ] || return 1
    [ -z "$h" ] || [ "$h" = "$n" ] || return 1
    h="$n"
  done
  grep -qxF "$h" "$key.slot" || return 1
  printf '%s\n' "$h"
}

# pr_made_here <dir> <N> <branch> <session_prs JSON> <transcript> <plan|-> [<other plans>] -> true
# when this session made PR #N of <dir>'s repo: its plan's Phases name #N (bare, not <repo>#N), it
# opened or merged it (session_prs, a Forgejo repo's host dropped, since the clone's origin names
# only owner/repo), or, when no plan in <other plans> (newline-separated: the plans of the other
# windows in this worktree) names #N, its transcript holds the PR's URL or it pushed <branch> (the
# command, or git's `-> <branch>` line for a bare `git push`). A PR belongs to the plan it served:
# worktrees and branch names are shared and recycled, and a session that reads another window's PR
# (`gh pr view` prints its URL) holds it in its transcript. trader-real-money-plan read LANDED on
# #42 and #50 of so-how-do-i-velvet-pine, run in another window of its worktree (ar-492).
pr_made_here() {
  local repo n="$2" br="$3" t="$5" plan="$6" other re
  repo="$(origin_repo "$1")"
  phases_name "$plan" "$n" && return 0
  # bounded: a number, flag or timestamp
  jq -e --arg r "${repo,,}" --argjson n "$n" 'any(.[]; (.repo | ascii_downcase | split("/")[-2:] | join("/")) == $r and .number == $n)' \
    <<<"$4" >/dev/null 2>&1 && return 0
  # The same plan under another account's plans dir is this plan, not another window's.
  while IFS= read -r other; do
    [ -n "$other" ] && [ "${other##*/}" != "${plan##*/}" ] && phases_name "$other" "$n" && return 1
  done <<<"${7:-}"
  [ -f "$t" ] || return 1
  [ -n "$repo" ] && grep -qiE "github\.com/$(re_quote "$repo")/pull/$n([^0-9]|$)" "$t" && return 0
  [ "$br" != - ] || return 1
  re="$(re_quote "$br")"
  grep -qE "(git push[^\"]*( |:|refs/heads/)| -> )$re([^A-Za-z0-9._/-]|$)" "$t"
}

# phases_name <plan|-> <N> -> true when the plan's ## Phases section names #N (bare, not <repo>#N).
phases_name() {
  [ "$1" != - ] && [ -f "$1" ] \
    && grep -qE "(^|[^A-Za-z0-9_./-])#$2([^0-9]|$)" <<<"$(sed -n '/^## Phases/,/^## /p' "$1")"
}

# landed_named <"#N,#M" | -> <plan files...> -> the PRs of that list that a plan's ## Phases section names
# (bare `#N`, as phases_name reads it), else -. Several plan files are one plan under other names (a copy,
# a pointer's canonical): any of them counts.
landed_named() {
  local list="$1" f n out=""; shift
  for n in ${list//,/ }; do
    for f in "$@"; do
      phases_name "$f" "${n#\#}" && { out="${out:+$out,}$n"; break; }
    done
  done
  echo "${out:--}"
}

# re_quote <text> -> <text> with ERE metacharacters escaped.
re_quote() { sess_store re-quote -- "$1"; }

# sibling_pr <dir> <session_prs JSON> -> "repo \t number \t ci \t head_oid" for the last OPEN PR
# this session opened in a repo other than <dir>'s, or nothing. A session that works in one clone
# can open its PR from another (ar-349, read STALLED "no PR" while that PR ran CI). A Forgejo PR
# (host/owner/repo) is skipped: gh cannot read its CI. Its CI is one
# `gh pr view` reused for FLEET_MAIN_TTL seconds across passes; a failed call
# (or an answer that is not a PR) adopts the PR with CI unknown (-), is not cached, nor retried in this pass, and is named unreadable so tick does not log the blink.
sibling_pr() {
  local own repo n file failed view
  own="$(origin_repo "$1")"
  IFS=$'\t' read -r repo n < <(jq -r --arg own "${own,,}" \
    'map(select(.state == "OPEN" and (.repo | test("^[^/]+/[^/]+$")) and (.repo | ascii_downcase) != $own)) | last // empty | [.repo, .number] | @tsv' <<<"$2")
  [ -n "${n:-}" ] || return 0
  file="$MAIN_CACHE/view_${repo//\//_}_$n.json"
  failed="$CACHE/view_failed_${repo//\//_}_$n"
  if [ -s "$file" ] && [ $(( $(date +%s) - $(date -r "$file" +%s) )) -lt "$FLEET_MAIN_TTL" ]; then
    view="$(cat "$file")"
  elif [ ! -f "$failed" ] && view="$(gh pr view "$n" --repo "$repo" --json statusCheckRollup,headRefOid 2>/dev/null)" \
       && jq -e 'has("headRefOid")' <<<"$view" >/dev/null 2>&1; then
    mkdir -p "$MAIN_CACHE"
    printf '%s\n' "$view" > "$file.$BASHPID" && mv "$file.$BASHPID" "$file"
  else
    [ -f "$failed" ] || { : > "$failed"; unreadable "gh pr view $repo#$n"; }
    blind_row; printf '%s\t%s\t-\t-\n' "$repo" "$n"; return 0
  fi
  # bounded: a number, flag or timestamp
  jq -r --arg r "$repo" --argjson n "$n" "$CI_JQ"' [$r, $n, ci, (.headRefOid // "-")] | @tsv' <<<"$view"
}

# pr_states <owner/repo or host/owner/repo (Forgejo)> -> the repo's PRs as a JSON array of {number, state, mergedAt},
# from the PR store (repo_prs, read once per pass): it keys on the repo the PR is in, not the cwd, since one
# session lands PRs in several. A repo the store cannot answer for is rc 1.
pr_states() {
  local out
  out="$(repo_prs "$1")" && [ -n "$out" ] || return 1
  jq -c 'map({number, state, mergedAt: .merged_at})' <<<"$out"
}

# inflight_done_items: the done items of this pass ($CACHE/qall) whose recorded PRs (`pr:`, "owner/repo#N ...")
# include one still OPEN in the PR store, one JSON line each, for the phase holders beside the live items.
# Its phases are in flight elsewhere: 2026-11-10 agent-land closed urgent-runs-now-p2 on public #1727
# while P3 rode private #733, done items held no phase, and hub/dotfiles:9 read LANDED "queue P3" (ar-1429).
# A repo the store cannot answer for holds nothing, so its phase reads as next, never as queued.
inflight_done_items() {
  # held: only an item that can hold a phase (a plan: field or a "Phase N of" task) costs a PR store read.
  local refs repo open="" sel='def held: select(.state == "done" and ((.plan // "") != ""
      or ((.task // "") | test("(?i)\\bphases? [^\\s:,]+ of "))));
    def refs: .pr // "" | tostring | split(" ") | map(select(test("^[^#]+#[0-9]+$")));'
  refs="$(jq -r "$sel"' held | refs[]' "$CACHE/qall")" || return 1
  [ -n "$refs" ] || return 0
  while IFS= read -r repo; do
    open+="$(pr_states "$repo" | jq -r --arg r "$repo" '.[] | select(.state == "OPEN") | "\($r)#\(.number)"')"$'\n'
  done < <(sed 's/#[0-9]*$//' <<<"$refs" | sort -u)
  jq -c --arg open "$open" "$sel"' ($open | split("\n")) as $o | held | select(refs | any(. as $p | $o | index($p)))' "$CACHE/qall"
}

# inflight_done: inflight_done_items, read once a run into $CACHE/inflight_done; a failed read is named
# unreadable and its row blind, so the phase reads as next, never as queued.
inflight_done() {
  pass_fill "$CACHE/inflight_done" inflight_done_fill
  cat "$CACHE/inflight_done"
}

# inflight_done_fill: inflight_done_items, what it read kept when it fails part way, under pass_fill.
inflight_done_fill() { inflight_done_items 2>/dev/null || { unreadable "done items' open PRs"; blind_row; }; }

# merged_prs <session_prs json> -> "#7,#9" for the PRs that merged, "-" for none (work_blockers' 23rd argument).
merged_prs() {
  jq -r 'map(select(.state == "MERGED") | "#\(.number)") | if length == 0 then "-" else join(",") end' <<<"$1"
}

# session_prs <transcript> -> the PRs this session opened or merged, as a JSON array of
# {repo, number, state, merged_at}. A PR its repo's list does not reach has a null state. A Forgejo alias host is
# read as the store's (so_canon_claims); collect runs so_canon_init once, so each row inherits the alias list.
session_prs() {
  local f="$1" prs repo
  [ -f "$f" ] || { echo '[]'; return; }
  prs="$(so_session_prs "$f" | so_canon_claims "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" 2>/dev/null | jq -c '.prs // []')" \
    || { unreadable "PR claims (project map or alias list)"; blind_row; echo '[]'; return; }
  [ -n "$prs" ] || { echo '[]'; return; }
  # a repo's whole PR list goes through a pipe, never argv: it outgrows an argument's 128 KB
  while IFS= read -r repo; do
    pr_states "$repo" | jq -c --arg r "$repo" '{($r): map({key: (.number | tostring), value: .}) | from_entries}' || :
  done < <(jq -r '.[].repo' <<<"$prs" | sort -u) |
    jq -sc --slurpfile p <(printf '%s\n' "$prs") '(add // {}) as $s | $p[0] | map(. + {state: $s[.repo][.number | tostring].state,
      merged_at: $s[.repo][.number | tostring].mergedAt})'
}

# prs_cell: session_prs output on stdin -> "<merged>/<total>", with a ? while any state is
# unknown, or - with no PRs.
prs_cell() {
  jq -r 'if length == 0 then "-" else
    "\(map(select(.state == "MERGED")) | length)/\(length)\(if any(.state == null) then "?" else "" end)" end'
}

# open_pr_ci <dir> <PR head branch> <pr> <head oid> <store ci> <red job ids> <shell job> [<chain>] -> an open PR's ci.
# The gate runs are on the PR's head branch, which a reused slot or a stacked branch does not share.
# A PR queued for the landing slot (queued_in) waits as a queued gate shell does: a red that is only the gate line is
# the slot refusing it, and any other red is the PR's own (ar-1285). A PR whose item waits on an `after:` item that is not done
# (<chain>, chain_hold) waits the same way: its gate is not dispatched until that item lands (ar-4314), and so does one
# the slot holder refused (slot_refuser, ar-3596): when that refusal alone turns its FAIL to PENDING (no gate on its head
# runs), the holder goes in <prs_key>.refused for pr_wait. A red whose jobs ran no steps is NOSTART.
# A checkout that lands on Forgejo (forge_of) has Forgejo task ids in <red>, which are not Actions jobs: its red is a
# check that is not a job (-), a real red, so no Actions read is tried and its gate-line and NOSTART readings, which need
# a job's steps, are off. The mirror clone's gh reads GitHub, where the task id is no job, and that failed read made
# close --self wait on "could not read" forever (home-config#2308, ar-8760). A forge that cannot be read
# (forge_of fails: an unbuilt fleet-sessions front) keeps the red, so its Actions read says what it could not read.
open_pr_ci() {
  local d="$1" prb="$2" pr="$3" oid="$4" ci="$5" red="$6" shell="$7" chain="${8:-}" h key f
  [ "${red:--}" = - ] || ! f="$(forge_of "$d")" || [ "$f" = origin ] || red=-
  [ -z "$FLEET_QUEUE_LABEL" ] || ! queued_in "$d" "$pr" || shell=queue
  [ -z "$chain" ] || [ "$shell" = gate ] || shell=queue
  ci="$(gate_ci "$d" "$prb" "$oid" "$ci" "$red" "$shell")"
  if [ "$ci" = FAIL ] && [ "$shell" != gate ] && [ "$shell" != queue ] && h="$(slot_refuser "$d" "$pr" "$red")"; then
    ci="$(gate_ci "$d" "$prb" "$oid" FAIL "$red" queue)"
    [ "$ci" != PENDING ] || ! key="$(prs_key "$d")" || printf '%s\t%s\n' "$pr" "$h" >> "$key.refused"
  fi
  [ "$ci" = FAIL ] && jobs_unstarted "$d" "$red" && ci=NOSTART
  printf '%s\n' "$ci"
}

# refused_wait <dir> <pr> -> the slot holder open_pr_ci found PR #<pr> waiting on this pass, or nothing.
refused_wait() {
  local key
  key="$(prs_key "$1")" && [ -f "$key.refused" ] || return 0
  awk -F'\t' -v p="$2" '$1 == p { h = $2 } END { if (h != "") print h }' "$key.refused"
}

# open_pr_owner <owner/repo#n, lowercased> <state regex> <fields, space list> <own slugs, comma list|-> <sid> <me>
# <queue lines: q_row> [<land: 1 also takes a land step of the PR>] -> the slug of the first item whose state matches, that
# is not one of the own slugs, not this session's own (pr_owner's <sid> and <server:tmux session>; empty for none) unless
# it is queued, and whose <fields> (pr, open_pr) list the PR, or with <land> 1 whose title makes it a land step of the PR
# (.local/lib/land-step.jq lands_pr, ar-9523), else nothing. The one lookup pr_owner (ar-5184) and base_red_owner (ar-1513) share.
open_pr_owner() {
  jq -rn --arg ref "$1" --arg keep "$2" --arg fields "$3" --arg own ",$4," --arg sid "$5" --arg me "$6" --arg land "${8:-0}" "${LAND_STEP_JQ:?land-step.jq not loaded}"'first(inputs
    | select(.state // "" | tostring | test($keep))
    | select(.slug as $s | $own | contains("," + $s + ",") | not)
    | select((.state == "queued") or ((((.session // "") == $me and $me != "")
        or (((.session // "") | . == "" or . == ($me | sub("^[^@:]*@"; ""))) and $sid != "" and ((.sessions // "") | split(" ") | any(. == $sid)))) | not))
    | select(([.[$fields | split(" ")[]]] | map(. // "" | tostring | ascii_downcase | split(" ")[]) | any(. == $ref))
        or ($land == "1" and lands_pr($ref))) | .slug) // empty' <<<"$7" 2>/dev/null
}

# base_red_owner <dir> <pr> <queue lines: q_row> <the row's item slugs, comma list|-> -> the slug of an item that is not done, is not
# one of the row's own, and records PR #<pr> of <dir>'s repo in its pr: or open_pr: list (owner/repo#N, forge names case-blind),
# else nothing. An item lists only a PR whose body names it (agent-queue check_pr_claim, bk-306), so this reads a PR that is
# that item's work too: its red is the base's until that item lands, so its session waits on the item and is not STALLED CI red. Why: platform#1493 sat red behind develop's
# Android E2E red while fix-ci-android-mobile-e2e-red-on-develop worked it, and its session was nudged once per head (ar-1513).
base_red_owner() {
  local repo
  [[ "$2" =~ ^[0-9]+$ ]] && repo="$(origin_repo "$1" 2>/dev/null)" && [ -n "$repo" ] || return 0
  open_pr_owner "${repo,,}#$2" '^(?!done$)' 'pr open_pr' "${4:--}" '' '' "$3"
}

# pr_not_here <host> <state> <queue lines: q_row> <item slugs, comma list|-> <pr_made_here's arguments...> -> true when the row's branch
# PR is not this session's work. A finished one (MERGED or CLOSED) on this machine is not when pr_made_here
# says another session made it. An open one is unlanded work in this tree, except on a validate item's
# session: it reviews the author item's PR from a worktree cut at its head (cmd_validate in fleet-dispatch),
# and once it records a fail verdict (validate_failed_here) the PR is the author item's to fix.
# validate-ar-5194-3edd08df read keep "land it: PR #3435 open" after failing it (ar-5260). A pass keeps
# it: the validate session lands it itself. With no verdict yet the review is still left here, so a
# session that died mid-review is not closed as done.
pr_not_here() {
  local host="$1" state="$2" q="$3" islugs="$4"; shift 4
  case "$state" in
    MERGED | CLOSED) [ "$host" = - ] && [ -s "$5" ] && ! pr_made_here "$@" ;;
    OPEN) validate_failed_here "$q" "$islugs" ;;
    *) return 1 ;;
  esac
}

# validate_failed_here <queue lines: q_row> <item slugs, comma list|-> -> true when one of the items is a validate
# item (tagged validate) that records a fail verdict, as the validate brief has it set before it runs agent-land.
# Its verdict_head is not compared: a push after the fail is a new head, reviewed by a new validate item.
validate_failed_here() {
  [ "$2" != - ] && jq -ne --arg s ",$2," 'any(inputs; (.slug as $x | $s | contains("," + $x + ","))
    and ((.tags // "") | if type == "array" then join(" ") else tostring end | [splits("\\s+")] | index("validate") != null)
    and .verdict == "fail")' <<<"$1" >/dev/null 2>&1
}

# validate_hold <queue lines: q_row> <the row's item slugs, comma list> <PR head oid> <clone|-> -> what agent-land's validate_gate
# would say of this head (it reads the item's record; the gate reads the `review` status agent-land --verdict posts beside it):
# "failed <validate slug>" when an item's validate item (its `validate:`) records a fail verdict that
# covers it, "<validate slug>, a second agent's review" while that item is live on it (queued, running, waiting or review,
# filed under validate_item_slug in pr-slug.sh) and has not landed it, a pass included, else nothing. agent-land merges critical work (and a
# gate-change PR or a sampled tier-3 item) only on a pass, so neither PR is the session's to land: 2026-11-24 #3435 read STALLED green, not merged after
# validate-ar-5194-3edd08df failed it, and the shepherd nudged agent-13 to land it (ar-5286). The live states follow
# validate_gate's; change them together.
validate_hold() {
  local v vd vh st
  [ "${2:--}" != - ] && [ "${3:--}" != - ] || return 0
  IFS=$'\t' read -r v vd vh st < <(jq -rn --arg s ",$2," '[inputs] as $all
    | first($all[] | select(.slug as $x | $s | contains("," + $x + ",")) | .validate // "" | select(. != "")) as $v
    | first($all[] | select(.slug == $v)) | [$v, (.verdict // "-"), (.verdict_head // "-"), .state] | @tsv' <<<"$1" 2>/dev/null)
  [ -n "${v:-}" ] || return 0
  if [ "$vd" = fail ] && head_covers "${4:--}" "$3" "$vh" && merges_clean "${4:--}" "$3" "$vh"; then echo "failed $v"
  elif [[ "$st" =~ ^(queued|running|waiting|review)$ ]] && [ "$vd" != fail ] && head_covers "${4:--}" "$3" "${v##*-}"; then
    echo "$v, a second agent's review"
  fi
}

# head_covers <clone|-> <PR head oid> <sha> -> exit 0 when the PR head is <sha>, or adds to it nothing but merges of the base
# (agent-land's covers: its catch_up merges <base> in before validate_gate reads the verdict). A clone that lacks either
# commit, or no clone, covers only the head itself.
head_covers() {
  [ -n "$3" ] && [ "$3" != - ] || return 1
  [[ "$2" == "$3"* ]] && return 0
  [ "$1" != - ] && git -C "$1" merge-base --is-ancestor "$3" "$2" 2>/dev/null &&
    [ "$(git -C "$1" rev-list --count --no-merges "$2" "^$3" "^$(default_base "$1")" 2>/dev/null)" = 0 ]
}

# merges_clean <clone|-> <PR head oid> <sha> -> exit 0 when every merge the PR head adds to <sha> outside the base is git's own
# merge of its two parents (the tree `git merge-tree --write-tree` makes): agent-land's clean_merges, across which a fail
# verdict holds; a merge that resolved a conflict gets a new validate item. Change them together.
merges_clean() {
  local out m p1 p2 more t
  [[ "$2" == "$3"* ]] && return 0
  out=$(git -C "$1" rev-list --merges --parents "$2" "^$3" "^$(default_base "$1")" 2>/dev/null) || return 1
  while read -r m p1 p2 more; do
    [ -n "$m" ] || continue
    [ -z "$more" ] && t=$(git -C "$1" merge-tree --write-tree "$p1" "$p2" 2>/dev/null) || return 1
    [ "${t%%$'\n'*}" = "$(git -C "$1" rev-parse "$m^{tree}")" ] || return 1
  done <<<"$out"
}

# pr_wait <git> <pr state> <sibling repo> <clone> <ci> <pr> <head oid> <chain> [<queue lines: q_row> <item slugs> <base health>] -> two lines: the landing-slot wait, then
# the wait the bucket reads (empty when none). A PR of this clone's repo riding an open landing train waits on that
# train's gate, one queued for the landing slot waits its turn, and one the slot holder refused waits on that holder
# (slot_refuser), unless its own Checks are red past the slot's refusal (git_facts left ci FAIL). Past that, a green or unknown-CI PR whose item is `after:` an item that is not done (<chain>,
# chain_hold) waits on it, not STALLED green, not merged (ar-4420); its red gate line is open_pr_ci's. Past those, a green
# or unknown-CI PR carries its item's validate verdict (validate_hold): a live validate item on its head is a wait, and a
# fail on its head is "failed <slug>", never landable (ar-5286). The fail's `review` status is no CI (pr-ci.sh). Past all
# of those, one in GitHub's merge queue (merge_queued) waits on that queue, which merges it unless its merge_group run fails (ar-9157). A red PR whose base reads RED
# (main_health) and that another live item claims (base_red_owner) waits on that item (ar-1513).
pr_wait() {
  local g="$1" state="$2" xr="$3" gd="$4" ci="$5" pr="$6" oid="$7" chain="$8" tn="" land="" w h
  [ "$g" = 1 ] && [ "$state" = OPEN ] && [ "$xr" = - ] || { printf '\n\n'; return 0; }
  if [ "$gd" != - ]; then
    [ "$oid" = - ] || tn="$(train_of "$gd" "$pr" "$oid")"
    if [ -n "$tn" ]; then land="train #$tn"
    elif [ "$ci" != FAIL ] && [ -n "$FLEET_QUEUE_LABEL" ] && queued_in "$gd" "$pr"; then land="the landing queue"
    elif [ "$ci" = PENDING ] && h="$(refused_wait "$gd" "$pr")" && [ -n "$h" ]; then land="slot holder #$h"; fi
  fi
  w="$land"
  if [ -z "$w" ]; then case "$ci" in FAIL | PENDING | NOSTART) ;; *)
    if [ -n "$chain" ]; then w="after: $chain"; else w="$(validate_hold "${9:-}" "${10:--}" "$oid" "$gd")"; fi
    if [ -z "$w" ] && [ "$gd" != - ] && merge_queued "$gd" "$pr"; then w="GitHub's merge queue"; fi ;; esac; fi
  if [ -z "$w" ] && [ "$ci" = FAIL ] && [ "${11:--}" = RED ] && [ "$gd" != - ] && h="$(base_red_owner "$gd" "$pr" "${9:-}" "${10:--}")" &&
    [ -n "$h" ]; then w="base red, owned by $h"; fi
  printf '%s\n%s\n' "$land" "$w"
}

# handed_item <item_of's answer> <its relation> <pr state> <queue lines: q_row> <clone|-> <sibling repo|-> <pr> <dirty>
# <in_pr> <job> <session id> <server:tmux session> [<the item's board row, project:id|->] -> the item the bucket reads:
# handed:<slug> pr <n> when the PR is open, pr_owner names an open item that owns it, and handed_off passes on it, so the
# row reads the PR as that item's: with the answer - or moved:, an item whose pr: lists it (a re-gate item it was handed
# to, ar-5184) or a land step of it; with own: or here:, a land step of it only, the follow-up the session filed to land
# its item's PR behind a blocker (agent-land <N> --item <slug>, held after: it; landing.md "Blocked on another queue
# item"), while a re-gate item beside a running item is still that item's work, and the session's own items are never their
# own owner (a land step requeued while its session holds it). agent-33 sat keep on #5733 with
# ar-9360 waiting here and land-ar-9360-once-git-kblab-me-answers queued behind hold:forgejo (ar-9523);
# handed:row:<id> pr <n> when no item does, the answer is moved: and the item's own board row is gated and names the PR
# (gated_row_owner: the item was returned to its row with the PR, ar-8167); else the answer, so a moved: one keeps its
# relation everywhere the PR is still this session's (validate_failed_bucket, work_blockers).
handed_item() {
  local h="" repo o
  if [ "$3" = OPEN ]; then
    case "$2" in
      - | moved) h="$(pr_owner "$4" "$5" "$6" "$7" "${11}" "${12}")" ;;
      own | here) o="${1#*:}"; h="$(pr_owner "$4" "$5" "$6" "$7" "${11}" "${12}" '' "${o%% *}")" ;;
    esac
  fi
  if [ -z "$h" ] && [ "$3" = OPEN ] && [ "$2" = moved ] && [ "${13:--}" != - ] && repo="$(pr_repo "$5" "$6")"; then h="$(gated_row_owner "${13}" "$repo" "$7")"; fi
  if [ -n "$h" ] && handed_off "handed:$h pr $7" "$7" "$8" "$9" "${10}"; then echo "handed:$h pr $7"; else echo "$1"; fi
}

# pr_owner <queue lines: q_row> <clone|-> <sibling repo|-> <pr> [<session id> <server:tmux session> [<fields: pr, '' for
# none> [<own slugs, comma list|->]]] -> the slug of the first open item (queued, running, waiting or review) whose pr: lists <repo>#<pr> (<repo>:
# pr_repo), or that is a land step of it (its title, lands_pr), else nothing. A bare pr:
# number names no repo and so no PR here. An item running, waiting or parked in this session (item_of's here rule: its
# session:, or its sessions: with no session:) is this session's own even when item_of could not join it, so it owns nothing here.
# A fleet worker's item records the bare <server>:<session> of its <host>@ row: with its sessions: id it is the row's own (ar-5878).
pr_owner() {
  local repo
  [[ "${4:-}" =~ ^[0-9]+$ ]] && repo="$(pr_repo "$2" "$3")" || return 0
  open_pr_owner "$repo#$4" '^(queued|running|waiting|review)$' "${7-pr}" "${8:--}" "${5:-}" "${6:-}" "$1" 1
}

# pr_repo <clone|-> <sibling repo|-> -> the PR's <owner>/<repo>, lowercased: the sibling repo of a PR sibling_pr found, else
# the clone's origin; exit 1 with neither.
pr_repo() {
  local r="${2:--}"
  if [ "$r" = - ]; then [ "${1:--}" != - ] && r="$(origin_repo "$1")" || return 1; fi
  printf '%s\n' "${r,,}"
}

# salvaged_here <queue lines: q_row> <slug> <dir> -> exit 0 when the item that moved on from this session carries this
# checkout's HEAD in its `salvage:` (`<branch>@<sha>`): that sha, or one built on it by a later run's handoff.
# agent-queue handoff writes it only once that head is on origin, and the item's next start begins from it,
# so the branch is not this session's to land (ar-2777). A sha this clone lacks holds nothing.
salvaged_here() {
  local sv
  sv="$(jq -nr --arg s "$2" 'first(inputs | select(.slug == $s) | .salvage // empty)' <<<"$1" 2>/dev/null)"
  [ -n "$sv" ] && git -C "$3" merge-base --is-ancestor HEAD "${sv##*@}" 2>/dev/null
}

# superseded_here <queue lines: q_row> <slug> <clone> <ahead paths> <head epoch> -> exit 0 when the item that moved on from
# this session landed (outcome landed, agent-queue's one rule) with merged commits (another run of it landed the work), every file this branch
# holds ahead of the base is one those commits changed, and HEAD (committer time) is no newer than the newest
# of them: the commits here were a draft the landing came after, so nothing is left to land. An edit made
# after the merge, a merged commit <clone> lacks, or a path no merge changed holds the branch. Each merge
# counts by its first-parent diff, so a rebase-merged PR shows only its last commit's files: that fails
# closed, never open. ar-5157: razer-laptop dotfiles-agent-20 kept two unpushed commits of ar-2751 after
# #3349 landed it from another session, read STALLED four days, and takeover refused it ("its commits are
# not pushed").
superseded_here() {
  local d="$3" paths="$4" head_at="${5:-}" m c t newest=0 changed=""
  [ -n "$paths" ] && [ "$d" != - ] && [[ "$head_at" =~ ^[0-9]+$ ]] || return 1
  m="$(jq -nr --arg s "$2" 'first(inputs | select(.slug == $s and .outcome == "landed")
    | .merged // empty)' <<<"$1" 2>/dev/null)"
  [ -n "$m" ] || return 1
  for c in $m; do
    t="$(git -C "$d" log -1 --format=%ct "$c^{commit}" 2>/dev/null)" && [ -n "$t" ] || return 1
    [ "$t" -gt "$newest" ] && newest="$t"
    changed+="$(git -C "$d" diff --name-only "$c^1" "$c" 2>/dev/null)"$'\n'
  done
  [ "$head_at" -le "$newest" ] || return 1
  [ -z "$(grep -vxFf <(grep . <<<"$changed") <<<"$paths")" ]
}

# handed_on <host|-> <queue lines: q_row> <slug> <cwd> <clone|-> <worker row> -> exit 0 when a clean, PR-less branch whose item
# moved on holds nothing to land: on this machine its HEAD is the item's salvage (salvaged_here), or here or
# on a worker it only drafts what the item's merged commits landed (superseded_here; a worker's row carries
# ahead_paths and head_at, read against this machine's clone of its repo).
handed_on() {
  local host="$1" q="$2" slug="$3" cwd="$4" gd="$5" row="$6"
  if [ "$host" = - ]; then
    salvaged_here "$q" "$slug" "$cwd" \
      || superseded_here "$q" "$slug" "$cwd" "$(ahead_paths "$cwd" "$(default_base "$cwd")")" \
           "$(git -C "$cwd" log -1 --format=%ct HEAD 2>/dev/null)"
  else
    [ "$gd" != - ] || return 1
    fetch_once "$gd" || :
    superseded_here "$q" "$slug" "$gd" "$(jq -r '.git.ahead_paths // [] | .[]' <<<"$row" 2>/dev/null)" \
      "$(jq -r '.git.head_at // empty' <<<"$row" 2>/dev/null)"
  fi
}

# item_open_prs <queue lines: q_row> <comma list of a session's own item slugs> -> the comma list of "<repo>#<n>" for each
# PR recorded on one of those running items (`open_pr:`, which agent-land sets before its checks, or `pr:`) that is OPEN
# in the PR store with CI not red. The PR rides another session's branch or a landing train's gate, so its owner lands it
# and the item's idle session has nothing to do: carried like a filed item, never STALLED (ar-3580: ucp-671 PR #2506 on
# agent-37's branch, in train #2919, read STALLED on agent-15). A red PR is nobody's landing, so the row stays STALLED.
# The store is read with its checks, once per repo per pass (repo_prs): a PR merged since the last poll reads open for
# at most one poll. A repo the store cannot answer for carries nothing. A green PR untouched for FLEET_GREEN_IDLE_MIN
# and not in the merge queue carries nothing either: a lander or train that holds it pushes, edits or merges it well inside that, so no one is
# landing it and its session reads STALLED, which the shepherd nudges (2026-12-15: 17 green PRs sat 2 days after
# agent-land died on the private forge's 403, their sessions read WORKING and nothing re-ran a landing).
# A lander's item (item_landers) records the PR its own session lands, so it carries nothing: a live agent-land
# reads WORKING already (ar-9777).
: "${FLEET_GREEN_IDLE_MIN:=240}"   # mechanism: a landing touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any live one
[[ "$FLEET_GREEN_IDLE_MIN" =~ ^[0-9]+$ ]] || FLEET_GREEN_IDLE_MIN=240
# shellcheck source=../../../lib/fmt.sh
[ -n "${JQ_EPOCH:-}" ] || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/fmt.sh"   # JQ_EPOCH: the iso-time owner
item_open_prs() {
  local refs repo out=""
  refs="$(jq -r --arg own ",$2," 'select(.state == "running" and (.pr_owner // "") != "land" and (.slug // "") != "" and (.slug as $s | $own | contains("," + $s + ",")))
      | ((.open_pr // "") + " " + (.pr // "" | tostring)) | split(" ")[] | select(test("^[^#]+#[0-9]+$"))' <<<"$1" 2>/dev/null | sort -u)"
  [ -n "$refs" ] || { printf -- -; return; }
  while IFS= read -r repo; do
    out+="$(repo_prs "$repo" | jq -r --arg r "$repo" --argjson idle "$((FLEET_GREEN_IDLE_MIN * 60))" "$JQ_EPOCH"'.[]   # bounded: one integer
      | select(.state == "OPEN" and (.ci // "") != "FAIL")
      | select(.ci != "PASS" or .merge_queue == true
          or ((.updated_at // "") | epoch // now) > now - $idle)
      | "\($r)#\(.number)"')"$'\n'
  done < <(sed 's/#[0-9]*$//' <<<"$refs" | sort -u)
  out="$(grep -xFf <(printf '%s\n' "$out") <<<"$refs" | paste -sd, -)"
  printf '%s' "${out:--}"
}

# session_carried <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> <own item slugs> -> what carries
# the session's own running items: the live items filed from them (carried_by) and the open PRs they record
# (item_open_prs), one comma list, or -.
session_carried() {
  local out
  out="$(carried_by "$1" "$2" "$3" "$4")"; out="${out#-}"
  if [[ "$3" == own:* ]]; then
    local prs; prs="$(item_open_prs "$1" "$5")"
    [ "$prs" = - ] || out="${out:+$out,}$prs"
  fi
  printf '%s' "${out:--}"
}
