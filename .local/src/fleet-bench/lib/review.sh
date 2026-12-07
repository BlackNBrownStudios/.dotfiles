# shellcheck shell=bash
# fleet-bench lib/review.sh: CI history of merged PRs and open PRs: the review, sections and prs subcommands (failed runs before merge, per-section gate reds, the PR and branch store readers).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ci_file -> the CI rows file, or /dev/null when there are none
ci_file() { [ -s "$CI" ] && printf '%s' "$CI" || printf /dev/null; }

# section_cfg -> the `sections` block of every tracker that has one, keyed by repo: {repo, gate,
# roots}. Roots decide a path's section, gate names the workflow that first-try means.
section_cfg() {
  [ -r "$BENCH_PROJECT_MAP" ] || { echo '{}'; return 0; }
  jq -c '[.trackers[] | objects | .sections // empty] | INDEX(.repo)' "$BENCH_PROJECT_MAP"
}

# merged_new <since> <cfg> -> repo, number, merge epoch and session_id (tab-separated, the one that may be empty last, since read folds two tabs into one) for every PR to count:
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
  local repo prs listed='[]'
  for repo in $(jq -r 'keys[]' <<<"$2"); do
    "$SCHEDULES_SYNC" sync-prs --wait "$repo" >&2 || true
    prs=$(pr_store "$repo" --state merged --since "$(date -u -d "@$1" +%FT%TZ)") || return 1
    # bounded: numbers, plus cfg, the repos' CI config and lim, the thresholds conf
    listed=$(jq -c --slurpfile l <(printf '%s\n' "$listed") --arg r "$repo" --argjson since "$1" \
      '$l[0] + map(select(.merged_at and (.merged_at | fromdateiso8601) >= $since)
                | {repo: $r, number, session_id: "", merged: (.merged_at | fromdateiso8601 | floor)})' <<<"$prs") || return 1
  done
  # bounded: numbers, plus cfg, the repos' CI config and lim, the thresholds conf
  outcomes_newest | jq -rs --argjson since "$1" --argjson cfg "$2" --slurpfile listed <(printf '%s\n' "$listed") --slurpfile c "$(ci_file)" "$JQ_LIB"'
    ($c | INDEX(key)) as $old
    | ($c | map(select($cfg[.repo] == null or .sections != null)) | INDEX(key)) as $have
    | [.[] | .session_id as $sid | (.prs // [])[]
       | select(.state == "MERGED" and .merged_at != null)
       | (.merged_at | fromdateiso8601 | floor) as $m | select($m >= $since)
       | {repo, number, session_id: $sid, merged: $m}] + $listed[0]
    | unique_by(key)
    | map(if claimed then . else .session_id = ($old[key].session_id // "") end)
    | map(. as $pr | $have[key] as $row | select($row == null or (($row | claimed | not) and ($pr | claimed))))
    | .[] | [.repo, .number, .merged, .session_id] | @tsv'
}

# ci_keep_newest -> the newest line per PR stays, so a recount replaces its row
ci_keep_newest() {
  [ -s "$CI" ] || return 0
  jq -cs "$JQ_LIB"'group_by(key) | map(last) | sort_by(.merged_epoch) | .[]' "$CI" > "$CI.tmp" && mv "$CI.tmp" "$CI"
}

# pr_ci <repo> <number> <session> <cfg> -> its size and the CI runs on its branch from its first
# commit to merge (earlier runs are a reused branch name), read from the run ledger (schedules-sync
# runs). Exit 3: the ledger does not sync the repo. Exit 4: it has not synced past the merge yet.
# Exit 5: its Forgejo says the PR does not exist (so_forgejo_pr). Exit 1: unreadable or stale.
# Red is failure, timed_out or startup_failure, and cancelled is superseded, not red. A Forgejo PR (repo host/owner/repo,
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
  # exit 5, the ledger down for every repo (a rate limit), cannot count it now: 5 here is a gone PR
  runs=$("$SCHEDULES_SYNC" runs "$ledger" --branch "$(jq -r .headRefName <<<"$pr")" --until "$(jq -r .mergedAt <<<"$pr")") \
    || { local rc=$?; [ "$rc" -ne 5 ] || return 1; return "$rc"; }
  runs=$(jq -c 'map({conclusion, workflowName: .workflow, workflowPath: .path, headSha: .sha, createdAt: .created_at,
    startedAt: (.started_at // .created_at), updatedAt: (.ended_at // .started_at // .created_at)})' <<<"$runs") || return 1
  if jq -e --arg r "$1" 'has($r)' <<<"$4" >/dev/null; then
    paths=$(commit_paths "$1" "$(jq -r .mergeCommit.oid <<<"$pr")") || return 1
  fi
  # bounded: numbers, plus cfg, the repos' CI config and lim, the thresholds conf
  jq -cn --slurpfile prf <(printf '%s\n' "$pr") --slurpfile runsf <(printf '%s\n' "$runs") --arg repo "$1" --argjson n "$2" --arg sid "$3" \
     --argjson cfg "$4" --arg paths "$paths" "$JQ_LIB"'
    def red: .conclusion | IN("failure", "timed_out", "startup_failure");
    def section($roots): split("/") as $c
      | first($roots[] | split("/") as $r
          | select(($c | length) > ($r | length) and ([range($r | length) as $i | $r[$i] == "*" or $r[$i] == $c[$i]] | all))
          | $c[:$r | length] | join("/")) // "other";
    $prf[0] as $pr | $runsf[0] as $runs | ([$pr.createdAt, ($pr.commits // [])[].committedDate] | map(fromdateiso8601) | min) as $start
    | ($pr.mergedAt | fromdateiso8601) as $merged
    | ($runs | map(select((.createdAt | fromdateiso8601) as $c | $c >= $start and $c <= $merged))) as $r
    | {repo: $repo, number: $n, session_id: $sid, merged_epoch: $merged, merged_at: ($merged | iso),
       additions: ($pr.additions), deletions: ($pr.deletions), ci_runs: ($r | length),
       ci_red: ($r | map(select(red)) | length)}
      + ($cfg[$repo] as $s | if $s == null then {} else
          ($r | map(select(.workflowPath == $s.gate))) as $g
          | {sections: ($paths | split("\n") | map(select(. != "") | section($s.roots)) | unique),
             gate_runs: ($g | length), gate_red: ($g | map(select(red)) | length),
             gate_min: ($g | map((.updatedAt | fromdateiso8601) - (.startedAt | fromdateiso8601)) | add // 0 | . / 60 | round),
             green_lost: ([0, ($g | map(select(.conclusion == "success") | .headSha) | unique | length) - 1] | max)}
        end)'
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
  local t since start cfg new repo num sid merged row rc n=0 red=0 failed=0 unsynced=0 later=0 gone=0 msg days='' off=' ' hold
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
  new=$(merged_new "$since" "$cfg") || { report_outcome FAILED "merged PRs unreadable"; return 1; }
  # pr_ci reads each PR through so_pr_view, in a subshell that inherits the lib
  # shellcheck source=/dev/null
  [ -z "$new" ] || declare -F so_pr_view >/dev/null || . "$BENCH_SO_LIB" || { report_outcome FAILED "$BENCH_SO_LIB unreadable"; return 1; }
  # a recount leaves two lines for a PR until this runs, so it runs however the loop ends
  [ -z "$new" ] || { trap ci_keep_newest EXIT; trap 'exit 143' TERM INT HUP; }
  while IFS=$'\t' read -r repo num merged sid; do
    [ -n "$repo" ] || continue
    # a repo the ledger does not sync is learnt once per review, not paid a gh call per PR
    case "$off" in *" $repo "*) unsynced=$((unsynced + 1)); continue ;; esac
    rc=0
    if [[ "$repo" == */*/* ]] && ! forgejo_ready "$repo"; then rc=1
    else row=$(pr_ci "$repo" "$num" "$sid" "$cfg") || rc=$?; fi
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
sections_json() {
  # bounded: $1 is an epoch and $2 a day count
  outcomes_newest "" '{cost_usd, tokens_total, time_use: {work_min: .time_use.work_min}, prs}' | jq -cs --argjson t "$1" --argjson days "$2" --slurpfile c "$(ci_file)" "$JQ_LIB"'
    def gated: map(select(ran_gate));
    def mean(f): map(f | numbers) | ratio(add // 0; length);
    def stats: gated as $g | {prs: length, gated: ($g | length), with_session: (map(select(.share)) | length),
      first_try: ratio($g | map(select(first_try)) | length; $g | length),
      reds_per_pr: ratio($g | total(.gate_red); $g | length),
      gate_min_per_pr: ratio($g | total(.gate_min); $g | length),
      gate_h: ($g | total(.gate_min) / 60 | round), green_lost: total(.green_lost),
      cost_per_pr: mean(.share.cost), tokens_per_pr: (mean(.share.tokens) | if . then round else . end),
      work_min_per_pr: mean(.share.work)};
    def per($n): if . then . / $n else null end;
    ([.[] | . as $s | ((.prs // []) | map(select(.state == "MERGED"))) as $m | ($m | length) as $n | $m[]
      | {key: key, share: {cost: ($s.cost_usd | per($n)), tokens: ($s.tokens_total | per($n)), work: ($s.time_use.work_min | per($n))}}]
     | unique_by(.key) | INDEX(.key)) as $claimed
    | ($c | map(select(.sections != null and .merged_epoch > $t - $days * 86400 and .merged_epoch <= $t)
                | . + {share: $claimed[key].share})) as $rows
    | {days: $days, all: ($rows | stats),
       sections: ([$rows[] | .sections[] as $n | . + {section: $n}] | group_by(.section)
                  | map({section: .[0].section} + stats) | sort_by(-.gate_h, -.prs))}'
}

# sections_table <json> <top, 0 for all>
sections_table() {
  # bounded: numbers, plus cfg, the repos' CI config and lim, the thresholds conf
  jq -r --argjson top "$2" "$JQ_LIB"'def d: if . == null then "-" else tostring end;
    def mins: if . == null then "-" else round | tostring end;
    def usd: if . == null then "-" else "$\(round2)" end;
    def mtok: if . == null then "-" else "\(. / 1000000 | round1)M" end;
    def row($n): "| \($n) | \(.prs) | \(.first_try | d) | \(.reds_per_pr | d) | \(.gate_min_per_pr | mins) | \(.gate_h) | \(.green_lost) | \(.cost_per_pr | usd) | \(.tokens_per_pr | mtok) | \(.work_min_per_pr | mins) |";
    "| Section | PRs | First try | Gate reds per PR | Gate min per PR | Gate h | Greens lost | Cost per PR | Tokens per PR | Work min per PR |",
    "|---|---|---|---|---|---|---|---|---|---|",
    (.all | row("All PRs")),
    ((if $top > 0 then .sections[:$top] else .sections end)[] | row(.section)),
    "",
    "- A PR counts in every section it touches, so sections sum past All PRs. Greens lost is a green head a later commit replaced, for any reason. Gate columns cover the \(.all.gated) PRs that ran a gate, and cost, tokens and work the \(.all.with_session) of \(.all.prs) a session claims.",
    (if $top > 0 and (.sections | length) > $top then "- \(.sections | length - $top) more: `fleet-bench sections`." else empty end)' <<<"$1"
}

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
      created: .createdAt, updated: .updatedAt, commit: .commits.nodes[0].commit.committedDate, mergeable, url,
      checks: (.commits.nodes[0].commit.statusCheckRollup.state // "NONE")}'
}

# prs_forgejo -> prs_search's shape for every open PR of each Forgejo repo in the repo list, read from
# the PR store (`schedules-sync prs`, the one reader of it). The store holds no commit date and no
# mergeable verdict: commit is the PR's last update, so on Forgejo a comment or label does reset idle,
# and mergeable is UNKNOWN, which never trips. Only the PRs the repo owner's login authored count, as
# author:@me limits the GitHub side: a bot's (Renovate) are not the fleet's to land. A repo whose store cannot be read fails the whole read: nothing is left silently out.
prs_forgejo() {
  local repos r
  repos=$("$SCHEDULES_SYNC" repos 2>/dev/null | jq -r '.[] | select(.forge == "forgejo") | "\(.host)/\(.repo)"') || return 1
  while IFS= read -r r; do
    [ -n "$r" ] || continue
    pr_store "$r" --state open --checks | jq -c --arg r "${r#*/}" '($r | split("/")[0]) as $o | .[] | select(.author == $o) | {ref: "\($r)#\(.number)", branch, title, draft,
      created: .created_at, updated: .updated_at, commit: .updated_at, mergeable: "UNKNOWN", url,
      checks: ({NONE: "NONE", PENDING: "PENDING", FAIL: "FAILURE", PASS: "SUCCESS"}[.ci // "NONE"] // "NONE")}' || return 1
  done <<<"$repos"
}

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
  repos=$("$SCHEDULES_SYNC" repos 2>/dev/null) || return 1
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
# naming it in pr: or open_pr:, where agent-land records a PR until it merges; of several, the one
# furthest along: running, queued, waiting), and its class, at most one each: stranded (no running,
# waiting or queued item owns it, so nobody will land it; a review item's session has ended, so review
# counts as no owner) once idle past pr_idle_h_max; else blocked once idle past pr_blocked_h_max: checks
# still pending (CI that never started or hung, whoever owns it), or red checks or a conflict with no
# running or queued item on it (a running one's stall is the shepherd's, a queued one is the fix waiting
# its turn); else aged: a draft, or a PR opened before the last pr_window_d days, that no running or
# queued item works (a backlog the human decides on, not a fresh stall, but never unlisted); else none.
# A PR whose repo is a project the human turned off is class off whatever its state, so pr-stranded and
# pr-blocked never name it (ar-7109).
# branches: pushed branches no open PR names and no merged PR landed (prs_branches), idle past
# pr_idle_h_max, each one to land, open a PR for or delete.
prs_json() {
  local t=$1 prs items branches lim='{}' names=() offr='[]' off mapped repo p
  prs=$($BENCH_PRS_CMD | jq -sc .) || return 1
  off=$(dispatch_off_list) || { warn "prs: the off projects (#dispatch/off) cannot be read, so none is classed off"; off=; }
  if [ -n "$off" ]; then
    # the repo's name as adopt-prs resolves it: the last part of owner/repo
    mapfile -t names < <(jq -r '.[].ref | split("#")[0] | split("/") | last' <<<"$prs" | sort -u)
    mapped=$(PROJECT_MAP_FILE="$BENCH_PROJECT_MAP" project_of_repos_json "${names[@]}") ||
      { warn "prs: the PRs' repos cannot be mapped to projects ($BENCH_PROJECT_MAP)"; return 1; }
    offr=$(jq -r 'to_entries[] | "\(.key)\t\(.value)"' <<<"$mapped" |
      while IFS=$'\t' read -r repo p; do dispatch_off_project "$off" "$p" && printf '%s\n' "$repo"; done | jq -Rsc 'split("\n") | map(select(. != ""))')
  fi
  branches=$($BENCH_BRANCHES_CMD | jq -sc .) || return 1
  items=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -sc 'map(select(.pr or .open_pr) | {slug, state, refs: "\(.pr // "") \(.open_pr // "")"})') || return 1
  [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
  # bounded: numbers, plus cfg, the repos' CI config and lim, the thresholds conf
  jq -cn --argjson t "$t" --slurpfile p <(printf '%s' "$prs") --slurpfile i <(printf '%s' "$items") --slurpfile br <(printf '%s' "$branches") --argjson lim "$lim" --argjson offr "$offr" '
    def epoch: sub("\\.[0-9]+"; "") | fromdateiso8601;
    $p[0] as $prs | $i[0] as $items
    | {idle_h: ($lim.pr_idle_h_max // 24), blocked_h: ($lim.pr_blocked_h_max // 4), window_d: ($lim.pr_window_d // 30)} as $b
    | ([$items[] | . as $i | .refs | splits("[ ,]+") | select(length > 0) | {ref: ., slug: $i.slug, state: $i.state}]
       | group_by(.ref) | map({key: .[0].ref, value: (min_by(.state | {running: 0, queued: 1, waiting: 2}[.] // 3) | {slug, state})})
       | from_entries) as $own
    | {as_of: $t, bounds: $b,
       prs: [$prs[] | . + {idle_h: (($t - ((.commit // .updated) | epoch)) / 3600 | floor), owner: $own[.ref]}
         | (.owner == null or .owner.state == "review") as $orphan
         | ((.owner.state // "") | IN("running", "queued")) as $worked
         | ((.checks | IN("PENDING", "EXPECTED")) or ($worked | not) and ((.checks | IN("FAILURE", "ERROR")) or .mergeable == "CONFLICTING")) as $stuck
         | (.draft or ($t - (.created | epoch)) > $b.window_d * 86400) as $old
         | . + {class: (if (.ref | split("#")[0] | split("/") | last | IN($offr[])) then "off"
                        elif $old then (if $worked then "none" else "aged" end)
                        elif $orphan and .idle_h >= $b.idle_h then "stranded"
                        elif $stuck and .idle_h >= $b.blocked_h then "blocked"
                        else "none" end)}],
       branches: [$br[0][] | . + {idle_h: (($t - (.commit | epoch)) / 3600 | floor)} | select(.idle_h >= $b.idle_h)]}'
}

# cmd_prs [--json | --check stranded|blocked|aged|branches] -- the fleet's open PRs and which ones stall:
# stranded (nobody owns it), blocked (cannot land and nobody pushed), aged (a draft or a PR past the window
# that no live item works), off (its project is turned off), and the pushed branches no PR owns (salvage/* included): land, open a PR or
# delete. --check prints one line per PR or branch in that class and exits 1 when any is (stranded and
# blocked are Sentinel watches, pr-stranded and pr-blocked, so one that stays red masks no other); 2 when
# GitHub, Forgejo or the queue cannot be read.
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
           | if length == 0 then empty else "\(length) unowned branch\(if length > 1 then "es" else "" end)", (.[] | branch_line) end
         else [.prs[] | select(.class == $c)] | sort_by(-.idle_h)
           | if length == 0 then empty else "\(length) \($c) PR\(if length > 1 then "s" else "" end)", (.[] | line) end end)' <<<"$json") \
        || { echo "unreadable: fleet-bench prs could not class the PRs"; return 2; }
      [ -z "$out" ] || { printf '%s\n' "$out"; return 1; } ;;
    *) jq -r "$PRS_LINE"'"open PRs: \(.prs | length), stranded after \(.bounds.idle_h)h with no live item, blocked after \(.bounds.blocked_h)h idle, aged past \(.bounds.window_d)d or a draft, off when its project is off (#dispatch/off); idle counts from the last commit",
        (["stranded", "blocked", "aged", "off"][] as $c | [.prs[] | select(.class == $c)] | sort_by(-.idle_h)
          | "", "\($c): \(length)", (.[] | "  " + line)),
        "", "unowned branches (land, open a PR or delete): \(.branches | length)", (.branches | sort_by(-.idle_h) | (.[:20][] | "  " + branch_line), if length > 20 then "  and \(length - 20) more: fleet-bench prs --check branches" else empty end)' <<<"$json" ;;
  esac
}
