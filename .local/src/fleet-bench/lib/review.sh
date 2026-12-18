# shellcheck shell=bash
# fleet-bench lib/review.sh: CI history of merged PRs and open PRs: the review, sections and prs subcommands (failed runs before merge, per-section gate reds, the PR and branch store readers).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").
# What these reads gather is counted in Rust: `fleet-bench store review-*` (src/fleet/src/bench/review.rs).

# section_cfg -> the `sections` block of every tracker that has one, keyed by repo: {repo, gate,
# roots}. Roots decide a path's section, gate names the workflow that first-try means.
section_cfg() {
  [ -r "$BENCH_PROJECT_MAP" ] || { echo '{}'; return 0; }
  jq -c '[.trackers[] | objects | .sections // empty] | INDEX(.repo)' "$BENCH_PROJECT_MAP"
}

# merged_new <since> <cfg> <moved> -> repo, number, merge epoch and session_id (tab-separated, the one that may be empty last, since read folds two tabs into one) for every PR to count:
# what session-outcomes says merged since then, plus on a repo with sections whatever merged
# there, since about a third of those no session claims. A PR is counted once, except that a row
# from before its repo had sections or from before a session claimed it counts again, and
# ci_keep_newest drops the old one. A recount keeps the session an older row had. A sections repo's
# merges come from the PR store (pr_store), which holds its whole history, so no list is cut.
# Its store is refreshed first (`sync-prs --wait`, as agent-land does after a merge, but waiting out a
# pass that holds the store): a boot catch-up runs before or during schedules-sync's first pass, and
# `prs` refuses a store over 30 minutes old (ar-1090). A refresh that fails says why on stderr and
# leaves that check to decide.
merged_new() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads merged_new "$@"; return; }
  local repo d stores=()
  d=$(mktemp -d "$BENCH_READ_CACHE/review.XXXXXX") || return 1
  for repo in $(jq -r 'keys[]' <<<"$2"); do
    "$SCHEDULES_SYNC" sync-prs --wait "$repo" >&2 || true
    stores+=("$repo" "$d/store.${#stores[@]}")
    pr_store "$repo" --state merged --since "$(date -u -d "@$1" +%FT%TZ)" > "${stores[-1]}" || return 1
  done
  bench_store review-merged --since "$1" --cfg "$2" --ci "$CI" --moved "$3" --dir "$BENCH_OUTCOMES_DIR" "${stores[@]}"
}

# ci_moved -> moved_map (reds.sh) over the slugs of the pr-ci store and of the newest outcomes' PRs:
# every join on a PR's pr-ci row keys it under the slug its repo moved to, so a PR claimed under two
# slugs of a moved repo is one PR (BlackNBrownStudios/.dotfiles#4974 under Kblack0610/.dotfiles too,
# ar-9451). The outcomes are read too because once ci_keep_newest leaves one row, an outcome may be
# the only record of the old slug. Rows keep the slug they were written with.
ci_moved() {
  { [ ! -s "$CI" ] || jq -r 'select(.repo and .number) | .repo' "$CI" 2>/dev/null
    bench_store outcomes-newest --dir "$BENCH_OUTCOMES_DIR" 2>/dev/null | jq -r '.prs[]?.repo | strings' 2>/dev/null
  } | moved_map
}

# ci_keep_newest <moved> -> the newest line per PR (under its canonical slug by the ci_moved map
# <moved>) stays, so a recount replaces its row
ci_keep_newest() { bench_store review-keep-newest --ci "$CI" --moved "$1"; }

# review_guard <moved> -> on exit, however the review loop ends, ci_keep_newest <moved> runs, ahead of the trap that
# removes SCRATCH (scratch.sh), where pr_ci holds the ledger's stderr per PR until it decides to print it. <moved> is
# expanded into the trap now, since the trap runs after cmd_review's locals are gone.
review_guard() {
  exit_trap_add "ci_keep_newest $(printf %q "$1")"; trap 'exit 143' TERM INT HUP
}

# pr_ci <repo> <number> <session> <cfg> <scratch dir> -> its size and the CI runs on its branch from its first
# commit to merge (earlier runs are a reused branch name), read from the run ledger (schedules-sync
# runs; a moved GitHub repo under the slug it moved to). Exit 3: the ledger does not sync the repo.
# Exit 4: it has not synced past the merge yet. Exit 5: its Forgejo says the PR does not exist (so_forgejo_pr). Exit 1: unreadable or stale.
# Red is failure, timed_out or startup_failure, and cancelled is superseded, not red; nor is a run the ledger stamps pending_only, red only on a step that waits for another run (run-classes.toml [pending], ci_pending on the row, ar-8879). A Forgejo PR (repo host/owner/repo,
# session-outcomes.sh SO_PR_JQ) is read through that host's API, since gh speaks only to GitHub, and
# keeps its outcomes name on the row; the ledger names it forgejo:owner/repo. A repo with sections
# adds the PR's sections and its gate workflow's runs, the gate named by its file path, since a run's
# name is its run-name title ("Tests (affected)", "Tests (delta of N)") and changes per dispatch; green_lost is a green gate on an earlier head that a later
# commit replaced, main moving or a review change alike. A path inside no root is `other`.
pr_ci() {
  local pr runs paths='' ledger=$1
  if [[ "$1" == */*/* ]]; then
    pr=$(so_forgejo_pr "$1" "$2") || { [ $? -eq 3 ] && return 5; return 1; }
    ledger=$(so_ledger_repo "$1") || return 1
  else
    pr=$(so_pr_view "$1#$2" "$(so_pr_dir "$1#$2")" headRefName,createdAt,mergedAt,additions,deletions,commits,mergeCommit .) || return 1
  fi
  local rc=0 mrc=1 branch merged moved err="$5/runs.err"
  branch=$(jq -r .headRefName <<<"$pr") merged=$(jq -r .mergedAt <<<"$pr")
  runs=$("$SCHEDULES_SYNC" runs "$ledger" --branch "$branch" --until "$merged" 2>"$err") || rc=$?
  # A GitHub repo that moved is in the ledger under the slug GitHub answers now (repo_moved), while
  # its merges keep the slug they were recorded under: the 2026-12-07 merges of Kblack0610/.dotfiles
  # read "not in the run ledger" and were left out for good (ar-9067). The row keeps the recorded slug.
  # GitHub unreadable (repo_moved exit 2) cannot count it now, so it holds the cursor. The first
  # read's "not in the run ledger" is said only when no move answers, so a moved repo's PR it counts
  # prints nothing (a 6-day review printed it for 180 counted PRs).
  if [ "$rc" -eq 3 ] && [[ "$1" != */*/* ]]; then
    mrc=0; moved=$(repo_moved "$1") || mrc=$?
  fi
  [ "$mrc" -eq 0 ] || cat "$err" >&2
  [ "$mrc" -ne 2 ] || return 1
  if [ "$mrc" -eq 0 ]; then
    rc=0; runs=$("$SCHEDULES_SYNC" runs "$moved" --branch "$branch" --until "$merged") || rc=$?
  fi
  # exit 5, the ledger down for every repo (a rate limit), cannot count it now: 5 here is a gone PR
  [ "$rc" -ne 5 ] || return 1
  [ "$rc" -eq 0 ] || return "$rc"
  if jq -e --arg r "$1" 'has($r)' <<<"$4" >/dev/null; then
    paths=$(commit_paths "$1" "$(jq -r .mergeCommit.oid <<<"$pr")") || return 1
  fi
  bench_store review-row --repo "$1" --number "$2" --session "$3" --cfg "$4" \
    --pr <(printf '%s' "$pr") --runs <(printf '%s' "$runs") --paths <(printf '%s' "$paths")
}

# forgejo_ready <host/owner/repo> -> the lib loaded and the token read in this shell, so the
# subshell each pr_ci runs in inherits them and a review reads the token once, a failed read too
forgejo_ready() {
  [ -z "${SO_FORGEJO_ERR:-}" ] || return 1
  # shellcheck source=/dev/null
  declare -F so_forgejo_auth >/dev/null || . "$BENCH_SO_LIB" || return 1
  so_forgejo_auth "$1" || { say "$SO_FORGEJO_ERR"; return 1; }
}

# review_start <now> -> where the next window starts: BENCH_WINDOW_H back, or further back to the
# cursor review.last when that is older, though never more than BENCH_REVIEW_MAX_DAYS
review_start() {
  local c s=$(( $1 - BENCH_WINDOW_H * 3600 )) floor=$(( $1 - BENCH_REVIEW_MAX_DAYS * 86400 ))
  c=$(sed -n '1{/^[0-9][0-9]*$/p}' "$REVIEW_PASS" 2>/dev/null)
  [ -n "$c" ] || { echo "$s"; return 0; }
  [ "$c" -ge "$floor" ] || c=$floor
  [ "$c" -lt "$s" ] || c=$s
  echo "$c"
}

# cmd_review: the window reaches back to the last pass, so a failed or missed night is counted by
# the next one (ar-2852). A pass moves the cursor to its own start time, held back to the oldest PR
# it left for later (ledger not synced past it) or could not count; a PR in a repo the ledger does
# not sync, or one its forge says does not exist, is left out and holds nothing, so the nightly window
# passes it; a --days window that reaches it probes it again. A --days window moves it only when it reached the start.
cmd_review() {
  local t since start cfg moved new repo num sid merged row rc scratch n=0 red=0 failed=0 unsynced=0 later=0 gone=0 msg days='' off=' ' hold
  case "${1:-}" in
    '') ;;
    --days) days=${2:-}; [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "usage: fleet-bench review [--days N]"; return 2; } ;;
    *) say "usage: fleet-bench review [--days N]"; return 2 ;;
  esac
  mkdir -p "$DIR"
  t=$(now)
  start=$(review_start "$t"); since=$start hold=$t
  [ -z "$days" ] || since=$(( t - days * 86400 ))
  cfg=$(section_cfg) || { report_outcome FAILED "project map unreadable"; return 1; }
  moved=$(ci_moved) || moved='{}'
  new=$(merged_new "$since" "$cfg" "$moved") || { report_outcome FAILED "merged PRs unreadable"; return 1; }
  # pr_ci reads each PR through so_pr_view, in a subshell that inherits the lib
  # shellcheck source=/dev/null
  [ -z "$new" ] || declare -F so_pr_view >/dev/null || . "$BENCH_SO_LIB" || { report_outcome FAILED "$BENCH_SO_LIB unreadable"; return 1; }
  # a recount leaves two lines for a PR until this runs, so it runs however the loop ends (review_guard)
  [ -z "$new" ] || { scratch=$(scratch_mktemp -d) && review_guard "$moved"; } || { report_outcome FAILED "no scratch dir for the review"; return 1; }
  while IFS=$'\t' read -r repo num merged sid; do
    [ -n "$repo" ] || continue
    # a repo the ledger does not sync is learnt once per review, not paid a gh call per PR
    case "$off" in *" $repo "*) unsynced=$((unsynced + 1)); continue ;; esac
    rc=0
    if [[ "$repo" == */*/* ]] && ! forgejo_ready "$repo"; then rc=1
    else row=$(pr_ci "$repo" "$num" "$sid" "$cfg" "$scratch") || rc=$?; fi
    case $rc in
      0) ;;
      3) unsynced=$((unsynced + 1)); off+="$repo "; continue ;;
      4) later=$((later + 1)); [ "$merged" -ge "$hold" ] || hold=$merged; continue ;;
      5) say "$repo#$num left out: its forge says no such PR (pulls/$num is a 404)"; gone=$((gone + 1)); continue ;;
      *) say "cannot count $repo#$num"; failed=$((failed + 1)); [ "$merged" -ge "$hold" ] || hold=$merged; continue ;;
    esac
    printf '%s\n' "$row" >> "$CI"
    n=$((n + 1)); red=$((red + $(jq .ci_red <<<"$row")))
  done <<<"$new"
  # a PR with no row is picked up by the next run, so one bad PR never holds back the rest
  # a repo the run ledger does not sync has no CI facts: `schedules-sync repos` lists the repos it syncs
  [ "$unsynced" -eq 0 ] || say "$unsynced PRs left out: their repos are not in the run ledger (schedules-sync repos)"
  # a PR merged after the ledger's last sync is counted by the next review, once its runs are in
  [ "$later" -eq 0 ] || say "$later PRs merged after the run ledger's last sync, left for the next review"
  [ "$since" -gt "$start" ] || printf '%s\n' "$hold" > "$REVIEW_PASS"
  if [ "$failed" -gt 0 ]; then
    report_outcome FAILED "cannot count $failed PRs (gh, Forgejo or the run ledger), $n counted"
    return 1
  fi
  if [ "$n" -eq 0 ]; then
    msg="nothing new merged in the window"
    [ "$gone" -eq 0 ] || msg="nothing counted: $gone merged PRs their forge no longer has"
    report_outcome NOOP "$msg"
    return 0
  fi
  msg="$n PRs counted, $red CI reds"
  [ "$gone" -eq 0 ] || msg+=", $gone left out that their forge no longer has"
  say "$msg"
  report_outcome WORKED "$msg"
}

# sections_json <now> <days> -> what each section cost over the window. A row is a merged PR with
# sections; its session is whichever claims it in outcomes now (the row may predate the claim),
# and takes an equal share of that session's cost, tokens and work minutes. A session with no
# price stays out of the cost mean rather than counting as free.
sections_json() { bench_store review-sections --dir "$BENCH_OUTCOMES_DIR" --ci "$CI" --now "$1" --days "$2"; }

# sections_table <json> <top, 0 for all>
sections_table() { bench_store review-sections-table --top "$2" <<<"$1"; }

sections_section() {
  local j
  echo "## Sections"
  echo
  echo "Merged PRs in the last ${BENCH_SECTIONS_DAYS} days by section of the repo, from the paths each changed, the most gate hours first. First try is a PR whose gate never went red."
  echo
  j=$(sections_json "$1" "$BENCH_SECTIONS_DAYS") || { echo "- sections: ? (outcomes or pr-ci.jsonl unreadable)"; return 0; }
  [ "$(jq .all.prs <<<"$j")" -gt 0 ] || { echo "_No PR merged in a repo with sections in this window._"; return 0; }
  sections_table "$j" "$BENCH_SECTIONS_TOP"
}

cmd_sections() {
  local json=0 days="$BENCH_SECTIONS_DAYS" j
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --days) days=${2:-}; shift ;;
      *) say "usage: fleet-bench sections [--days N] [--json]"; return 2 ;;
    esac
    shift
  done
  [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "usage: fleet-bench sections [--days N] [--json]"; return 2; }
  j=$(sections_json "$(now)" "$days") || return 1
  if [ "$json" = 1 ]; then printf '%s\n' "$j"; else sections_table "$j" 0; fi
}

# prs_search -> one {ref, branch, title, draft, created, updated, commit, mergeable, checks, url} per
# open PR; commit is the last commit's date, which idle is measured from (updated moves on a comment, a
# label or CI churn); checks is the rollup state (SUCCESS, FAILURE, ERROR, PENDING, EXPECTED) or NONE
prs_search() {
  timeout 60 gh api graphql --paginate -F q="$BENCH_PRS_QUERY" -f query="$PRS_GRAPHQL" \
    --jq '.data.search.nodes[] | select(.number) | {ref: "\(.repository.nameWithOwner)#\(.number)", branch: .headRefName, title, draft: .isDraft,
      created: .createdAt, updated: .updatedAt, commit: .commits.nodes[0].commit.committedDate, mergeable, merge_queue: .isInMergeQueue, url,
      checks: (.commits.nodes[0].commit.statusCheckRollup.state // "NONE")}'
}

# prs_mergeable <owner/repo#N> -> MERGEABLE, CONFLICTING or UNKNOWN: one REST read of the PR, which
# makes GitHub compute the verdict the search only reports (the search never starts it: 21 dotfiles PRs
# read UNKNOWN for hours on 2026-12-18 while this read answered at once). null is still computing.
prs_mergeable() {
  local v
  v=$(timeout 20 gh api "repos/${1%#*}/pulls/${1##*#}" --jq '.mergeable') || return 1
  case $v in true) echo MERGEABLE ;; false) echo CONFLICTING ;; *) echo UNKNOWN ;; esac
}

# prs_resolve <prs file> <ref>... -- rewrites each named PR's mergeable in the file with its own read
# ($BENCH_MERGEABLE_CMD). The first read starts GitHub's compute; one still UNKNOWN is read again after
# each wait in BENCH_MERGEABLE_WAITS (seconds): GitHub sends no event when the compute finishes, and
# one still UNKNOWN after the last stays unread, so --check blocked says unreadable, never clear.
prs_resolve() {
  local f=$1 r v w m='{}' left=()
  shift
  for w in 0 $BENCH_MERGEABLE_WAITS; do
    [ "$w" = 0 ] || sleep "$w"
    left=()
    for r in "$@"; do
      v=$($BENCH_MERGEABLE_CMD "$r") || return 1
      m=$(jq -c --arg r "$r" --arg v "$v" '.[$r] = $v' <<<"$m")
      [ "$v" != UNKNOWN ] || left+=("$r")
    done
    [ "${#left[@]}" -gt 0 ] || break
    set -- "${left[@]}"
  done
  # bounded: one ref and verdict per unread PR, a handful a probe
  jq -c --argjson m "$m" '.mergeable = ($m[.ref] // .mergeable)' "$f" > "$f.new" && mv "$f.new" "$f"
}

# prs_forgejo -> prs_search's shape for every open PR of each Forgejo repo in the repo list, read from
# the PR store (`schedules-sync prs`, the one reader of it). The store holds no commit date and no
# mergeable verdict: commit is the PR's last update, so on Forgejo a comment or label does reset idle,
# and mergeable is UNKNOWN, which never trips. Only the PRs the repo owner's login authored count, as
# author:@me limits the GitHub side: a bot's (Renovate) are not the fleet's to land. ref keeps the host
# (host/owner/repo#44), so the GitHub mirror's own #44 is a different PR; an item's
# bare owner/repo#N names the Forgejo one (owners in review.rs, ar-9023). A repo whose store cannot be read fails the whole read: nothing is left silently out.
prs_forgejo() {
  local repos r
  repos=$(forgejo_repos) || return 1
  while IFS= read -r r; do
    [ -n "$r" ] || continue
    pr_store "$r" --state open --checks | jq -c --arg r "$r" '($r | split("/")[1]) as $o | .[] | select(.author == $o) | {ref: "\($r)#\(.number)", branch, title, draft,
      created: .created_at, updated: .updated_at, commit: .updated_at, mergeable: "UNKNOWN", url,
      checks: ({NONE: "NONE", PENDING: "PENDING", FAIL: "FAILURE", PASS: "SUCCESS"}[.ci // "NONE"] // "NONE")}' || return 1
  done <<<"$repos"
}

# forgejo_repos -> host/owner/repo, one a line, for each repo the PR store reads from Forgejo: its canonical forge,
# so a GitHub repo of the same owner/repo is that repo's mirror. The repo list is one cached read (bench_read)
# for this, prs_forgejo, prs_json and prs_branches.
forgejo_repos() { bench_read "$SCHEDULES_SYNC" repos 2>/dev/null | jq -r '.[] | select(.forge == "forgejo") | "\(.host)/\(.repo)"'; }

# prs_all -> every open PR, GitHub's then Forgejo's
prs_all() { prs_search && prs_forgejo; }

# prs_branches -> one {repo, branch, sha, commit, kind} per branch pushed to origin that no open PR
# names and whose work has not landed, from each project-map checkout's remote refs as last fetched
# (no fetch here: a check that waits on the network is its own outage). Landed: merged into the trunk,
# or the head of a merged PR in the PR store (a squash merge leaves the commits unmerged). kind is
# salvage for a salvage/* branch, else pushed. A repo the PR store does not sync is skipped: without
# its PRs every branch would read unowned.
prs_branches() {
  local dir repo key base seen=' ' prs repos
  repos=$(bench_read "$SCHEDULES_SYNC" repos 2>/dev/null) || return 1
  while IFS= read -r dir; do
    [ -e "$dir/.git" ] || continue
    repo=$(origin_repo "$dir") || continue
    case "$seen" in *" $repo "*) continue ;; esac
    seen+="$repo "
    base=$(merge_proof_ref "$dir") || continue
    # The store names a Forgejo repo host/owner/repo, a GitHub one owner/repo.
    key=$(jq -r --arg r "$repo" 'first(.[] | select(.forge == "forgejo" and .repo == $r) | "\(.host)/\(.repo)") // $r' <<<"$repos") || continue
    prs=$(pr_store "$key" --state all 2>/dev/null) || continue
    # One jq over the whole branch list: a clone holds thousands of branches, a process each is minutes.
    # commit is UTC with a Z (jq's date parser takes no offset). Owned: an open PR names the branch, or a
    # merged PR's head is this very commit. A PR whose head branch was deleted has a null branch in the
    # store (Forgejo answers head.ref refs/pull/N/head), which names no branch: as a key it aborted the
    # whole jq, so tilecast's branches went unread with four such PRs open (2026-12-07).
    git -C "$dir" for-each-ref --no-merged "$base" --format='%(refname:lstrip=3)%09%(objectname)%09%(committerdate:unix)' refs/remotes/origin |
      jq -Rnc --arg r "$repo" --arg base "${base#*/}" --slurpfile prs <(printf '%s' "$prs") '
        ($prs[0] | {open: (map(select(.state == "OPEN" and .branch != null) | {key: .branch, value: 1}) | from_entries),
                    merged: (map(select(.state == "MERGED" and .branch != null) | {key: "\(.branch) \(.head_sha)", value: 1}) | from_entries) }) as $p
        | inputs | split("\t") | {b: .[0], sha: .[1], t: (.[2] | tonumber)}
        | select(.b != $base and .b != "HEAD" and ($p.open[.b] | not) and ($p.merged["\(.b) \(.sha)"] | not))
        | {repo: $r, branch: .b, sha: .sha, commit: (.t | todate), kind: (if .b | startswith("salvage/") then "salvage" else "pushed" end)}'
  done < <(jq -r '.paths | keys[]' "$BENCH_PROJECT_MAP" 2>/dev/null)
}

# prs_json <now> -> {as_of, bounds, prs, branches}: each open PR with idle_h (since its last commit,
# else its last update: a comment, a label or CI churn never resets it), its owner (the live queue item
# naming it in pr: or open_pr:, where agent-land records a PR until it merges, or a validate item's review_pr:, which lands it on a pass, a bare owner/repo#N of a
# Forgejo repo naming its Forgejo PR and never the GitHub mirror's; of several, the one
# furthest along: running, queued, waiting), and its class, at most one each: stranded (no running,
# waiting or queued item owns it, so nobody will land it; a review item's session has ended, so review
# counts as no owner) once idle past pr_idle_h_max; else blocked once idle past pr_blocked_h_max: checks
# still pending (CI that never started or hung, whoever owns it), green with a running item that has not
# landed it (a live item is no proof of progress: 30 such PRs sat 1 to 6 days after the 2026-12-13 forge
# outage, every watch reading their item as at work; one the human merges, pr_owner human or a legal-pr or auth-pr item, waits on the human), or red checks
# or a conflict with no running or queued item on it (a queued one is the fix waiting its turn); else
# aged: a draft, or a PR opened before the last pr_window_d days, that no running or
# queued item works (a backlog the human decides on, not a fresh stall, but never unlisted); else none.
# A PR whose repo is a project the human turned off is class off whatever its state, so pr-stranded and
# pr-blocked never name it (ar-7109); so is one of a client's project this machine hides (project_visible): the
# human's own work PRs share the fleet's gh login, and client work is never the personal fleet's to land (ar-9893). A GitHub PR of a repo whose canonical forge is Forgejo is class mirror:
# no item can own it (a bare ref names the Forgejo PR) and the fleet never lands one (ar-9023).
# branches: pushed branches no open PR names and no merged PR landed (prs_branches), idle past
# pr_idle_h_max, each one to land, open a PR for or delete.
prs_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads prs_json "$@"; return; }
  local d names=() off mapped repo p lim='{}' out unread=()
  d=$(mktemp -d "$BENCH_READ_CACHE/review.XXXXXX") || return 1
  $BENCH_PRS_CMD > "$d/prs" || return 1
  : > "$d/off"
  off=$(dispatch_off_list) || { warn "prs: the off projects (#dispatch/off) cannot be read, so none is classed off"; off=; }
  mapfile -t names < <(bench_store review-pr-repos < "$d/prs")
  if [ "${#names[@]}" -gt 0 ]; then
    mapped=$(PROJECT_MAP_FILE="$BENCH_PROJECT_MAP" project_of_repos_json "${names[@]}") ||
      { warn "prs: the PRs' repos cannot be mapped to projects ($BENCH_PROJECT_MAP)"; return 1; }
    jq -r 'to_entries[] | "\(.key)\t\(.value)"' <<<"$mapped" |
      while IFS=$'\t' read -r repo p; do
        if dispatch_off_project "$off" "$p" || ! PROJECT_MAP_FILE="$BENCH_PROJECT_MAP" project_visible "$p"; then printf '%s\n' "$repo"; fi
      done > "$d/off"
  fi
  $BENCH_BRANCHES_CMD > "$d/branches" || return 1
  $BENCH_FORGEJO_CMD > "$d/forgejo" || return 1
  bench_read $BENCH_ITEMS_CMD > "$d/items" 2>/dev/null || return 1
  [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
  out=$(bench_store review-prs --now "$1" --prs "$d/prs" --items "$d/items" --branches "$d/branches" --lim "$lim" --off "$d/off" --forgejo "$d/forgejo") || return 1
  # A PR the search read UNKNOWN that would be blocked on a conflict: read it on its own and class again.
  mapfile -t unread < <(jq -r '.unread[]?' <<<"$out")
  [ "${#unread[@]}" -eq 0 ] || {
    prs_resolve "$d/prs" "${unread[@]}" || return 1
    out=$(bench_store review-prs --now "$1" --prs "$d/prs" --items "$d/items" --branches "$d/branches" --lim "$lim" --off "$d/off" --forgejo "$d/forgejo") || return 1
  }
  printf '%s\n' "$out"
}

# cmd_prs [--json | --check stranded|blocked|aged|branches] -- the fleet's open PRs and which ones stall:
# stranded (no running, queued or waiting item names it in pr:/open_pr:/review_pr: or lands it as a land step, and no review item
# is stacked on a live one: review.rs owners), blocked (cannot land and nobody pushed, or green and its running item has not landed it), aged (a draft or a PR past the window
# that no live item works), off (its project is turned off, or a client's this machine hides), mirror (a GitHub mirror PR of a Forgejo repo), and the pushed branches no PR owns (salvage/* included): land, open a PR or
# delete. --check prints one `RED <line>` per PR or branch in that class, so a Sentinel quarantine covers
# each one, not only the last line (sentinel-watch.sh watch_uncovered, ar-9657), and exits 1 when any is (stranded and
# blocked are Sentinel watches, pr-stranded and pr-blocked, so one that stays red masks no other); 2 when
# GitHub, Forgejo or the queue cannot be read, or (blocked) GitHub has not yet computed whether a PR that would
# be blocked on a conflict conflicts (mergeable still UNKNOWN after prs_json read it on its own: review.rs unread_conflict) and no PR is RED; with a RED it names them.
cmd_prs() {
  local json out usage="usage: fleet-bench prs [--json | --check stranded|blocked|aged|branches]"
  case "${1:-}" in
    ""|--json) ;;
    --check) case "${2:-}" in stranded|blocked|aged|branches) ;; *) say "$usage"; return 2 ;; esac ;;
    *) say "$usage"; return 2 ;;
  esac
  json=$(prs_json "$(now)") || { echo "unreadable: the open PRs (gh, the Forgejo PR store), the branches or the queue items"; return 2; }
  case "${1:-}" in
    --json) printf '%s\n' "$json" ;;
    --check) out=$(jq -r --arg c "$2" "$PRS_LINE"'
        (if $c == "branches" then .branches | sort_by(-.idle_h)
           | if length == 0 then empty else "\(length) unowned branch\(if length > 1 then "es" else "" end)", (.[] | "RED \(branch_line)") end
         else [.prs[] | select(.class == $c)] | sort_by(-.idle_h)
           | if length == 0 then empty else "\(length) \($c) PR\(if length > 1 then "s" else "" end)", (.[] | "RED \(line)") end end), (.unread | select(length > 0 and $c == "blocked") | "GitHub has not computed whether \(join(", ")) conflict with the base yet (it recomputes after each push to the base)")' <<<"$json") \
        || { echo "unreadable: fleet-bench prs could not class the PRs"; return 2; }
      [ -z "$out" ] || { [[ "$out" == *"RED "* ]] || { echo "unreadable: $out"; return 2; }; printf '%s\n' "$out"; return 1; } ;;
    *) jq -r "$PRS_LINE"'"open PRs: \(.prs | length), stranded after \(.bounds.idle_h)h with no live item, blocked after \(.bounds.blocked_h)h idle, aged past \(.bounds.window_d)d or a draft, off when its project is off (#dispatch/off) or a client project hidden here, mirror when it is a GitHub mirror PR of a Forgejo repo; idle counts from the last commit",
        (["stranded", "blocked", "aged", "off", "mirror"][] as $c | [.prs[] | select(.class == $c)] | sort_by(-.idle_h)
          | "", "\($c): \(length)", (.[] | "  " + line)),
        "", "unowned branches (land, open a PR or delete): \(.branches | length)", (.branches | sort_by(-.idle_h) | (.[:20][] | "  " + branch_line), if length > 20 then "  and \(length - 20) more: fleet-bench prs --check branches" else empty end)' <<<"$json" ;;
  esac
}
