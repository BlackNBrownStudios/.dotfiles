# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# forge-pr.sh - read one PR from the forge its repo lives on: so_pr_view (gh for a GitHub repo, Forgejo's
# API in gh's shape for a Forgejo one), so_branch_prs, so_pr_dir and the so_forgejo_* calls under them.
# Needs origin-repo.sh (so_forge_remote, so_forgejo_hosts) and, for so_map_forgejo and so_pr_dir, project-name.sh.

_FORGE_PR_LIB="${SO_LIB:-$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")}"
# shellcheck source=origin-repo.sh
declare -F so_forgejo_hosts >/dev/null || . "$_FORGE_PR_LIB/origin-repo.sh" || return 1
# shellcheck source=fmt.sh
[ -n "${JQ_EPOCH:-}" ] || . "$_FORGE_PR_LIB/fmt.sh" || return 1   # JQ_EPOCH, for so_branch_prs
# shellcheck source=fan-out.sh
declare -F fan_out >/dev/null || . "$_FORGE_PR_LIB/fan-out.sh" || return 1   # fan_out, for so_forgejo_pages

# project-name.sh (PROJECT_NAME_LIB names another, a test's): without project_map_file, so_map_forgejo read
# no map, so a ref with no checkout went to gh and 'kblack0610/.dotfiles-private#801' read the mirror's PR (ar-12289).
# shellcheck source=../../.config/shared-hooks/project-name.sh
declare -F project_map_file >/dev/null || . "${PROJECT_NAME_LIB:-$_FORGE_PR_LIB/../../.config/shared-hooks/project-name.sh}" || return 1

# The Forgejo client is fleet-forge (fleet_forge, origin-repo.sh), agent-core's forge module; the
# so_forgejo_* functions here are one-line calls of it, but for
# so_forgejo_pages and so_branch_prs, which page in bash over so_forgejo_get (in parallel on fan_out, and
# bounded by since) until P16 moves paging. SO_FORGEJO_ERR says why so_forgejo_auth failed:
# rc 1 = no token or the read failed (worth a retry), rc 2 = the host is not listed (never called).
# Seams: SO_CURL SO_RBW SO_FORGEJO_ENTRY SO_FORGEJO_GATE_WAIT SO_FORGEJO_GATE_TRIES SO_FORGEJO_PAGE.
# The page size of those bash pages, Forgejo's MAX_RESPONSE_ITEMS (fleet-forge's PAGE is the same 50); a test's
# smaller one reaches forge-pr through the environment.
: "${SO_FORGEJO_PAGE:=50}"   # mechanism: Forgejo's MAX_RESPONSE_ITEMS, the page it serves
# so_forgejo_pr HOST/OWNER/REPO NUMBER - one PR in the `gh pr view --json
# state,headRefName,headRefOid,body,createdAt,mergedAt,closedAt,additions,deletions,changedFiles,mergeCommit` shape (headRefName
# is `#N`). Why it failed goes to stderr. Fails 3 when the forge says the PR does not exist (a JSON 404
# while the repo's pull list still reads). The rules and their history: agent-core forge/api.rs Client::pr.
so_forgejo_pr() { fleet_forge pr "$1" "$2"; }

# so_forgejo_checks HOST/OWNER/REPO SHA - the commit's statuses as gh's statusCheckRollup, [{state, name,
# context, detailsUrl}], so pr_ci (pr-ci.sh) reads them unchanged: a warning is a pass, and of each context
# and Actions run only the newest post is kept (agent-core forge/api.rs checks, ar-5884). A failed page
# fails the read, which callers retry as a lost one.
so_forgejo_checks() { fleet_forge checks "$1" "$2"; }

# so_forgejo_comments HOST/OWNER/REPO NUMBER - the PR's comments, oldest first, in one read (the list takes no page), as gh's
# comments field reads [{body, createdAt}] (agent-core forge/api.rs Client::comments). A failed page fails the read.
so_forgejo_comments() { fleet_forge comments "$1" "$2"; }

# so_pr_view <owner/repo#N or N> <checkout> <fields> <jq> -> <jq> over the PR's <fields>, as `gh pr view -q`
# prints it; fails when its forge cannot be read, 3 when gh says the PR does not exist (so_gh_pr_view).
# The one forge rule for reading a recorded PR
# (fleet-dispatch item_pr_state, agent-queue pr_state). A checkout that lands on Forgejo (so_forgejo_repo,
# home-config) is read from that forge's API in gh's shape (so_forgejo_pr,
# so_forgejo_checks): gh sees only its GitHub mirror, which has no PRs, so fix-traefik's reap logged
# "could not read" on every pass for two days (270 lines, 2026-11-08 to 11-10), and agent-queue's pr:
# holds spent 5,241 failed REST calls on 2026-11-14. There <fields> is fixed: <jq> sees only what
# so_forgejo_pr gives, plus statusCheckRollup and comments when <fields> names them (else that read is skipped).
# The forge is so_ref_forgejo's: the one the ref names, else the one the checkout lands on. On Forgejo the
# PR is the number on that Forgejo remote; else gh reads the repo the ref names, or a bare number from the checkout.
so_pr_view() {
  local n=${1##*#} repo pr ci=null cm=null rc=0
  repo=$(so_ref_forgejo "$1" "$2") || rc=$?
  if [ "$rc" -ne 0 ] && [ "$rc" -ne 1 ]; then return 1
  elif [ "$rc" -eq 0 ]; then
    # Authed in this shell, so the token is read once and both reads below carry it (each $(...) is a subshell).
    so_forgejo_auth "$repo" && pr=$(so_forgejo_pr "$repo" "$n" 2>/dev/null) || return 1
    if [[ ",$3," == *,statusCheckRollup,* ]]; then
      ci=$(so_forgejo_checks "$repo" "$(jq -r .headRefOid <<<"$pr")" 2>/dev/null) || return 1
    fi
    [[ ",$3," != *,comments,* ]] || cm=$(so_forgejo_comments "$repo" "$n" 2>/dev/null) || return 1
    # On stdin, never --argjson: a PR's comments have no size cap (one argv entry caps at 128 KB).
    printf '%s\n' "$pr" "$ci" "$cm" | jq -rs ".[0] + ({statusCheckRollup: .[1], comments: .[2]} | with_entries(select(.value != null))) | $4"
  elif [[ "$1" == */*#* ]]; then so_gh_pr_view "$(so_repo_here "$2" "${1%#*}" && echo 1)" "$n" "$3" "$4" -R "${1%#*}"
  else [ -n "$2" ] && (cd "$2" && so_gh_pr_view 1 "$n" "$3" "$4")
  fi
}

# so_ref_forgejo <ref> <checkout> -> HOST/OWNER/REPO to read <ref> on, with so_forgejo_repo's rc (1: gh); any
# code past 2 (3, 127: an unbuilt fleet-forge) is a forge it could not read, never gh.
# A ref is the owner/repo of its PR's URL, case and all, so a remote of <checkout> whose URL names exactly
# that repo names the ref's forge, whichever forge the checkout lands on now: .dotfiles-private flipped to
# Forgejo and its GitHub-era ref Kblack0610/.dotfiles-private#1488 was read as Forgejo PR 1488, so reap
# logged "could not read PR" and the item sat in running from 2026-12-01 (ar-7566); forge-failover is the
# same in reverse. Only a remote on a so_forgejo_hosts host or a GitHub host (host_is_github) names a
# forge, so no token goes to a host not listed. Case is the forge's mark (Kblack0610 on GitHub, kblack0610
# on Forgejo), so the match is exact: a case-blind one names both remotes. A ref no such remote names
# exactly, or one remotes on both forges name, and a bare number are read where the checkout lands (so_forgejo_repo).
# A GitHub-named ref on a Forgejo-canonical clone with no Forgejo remote stays rc 2, unread: a mirror-only
# clone cannot tell a pre-flip PR from a mirror ref (agent_queue_job_front.bats, "a Forgejo-canonical PR").
# With no checkout there is no remote, so the project map names the forge (so_map_forgejo): audio is not
# cloned on razer-laptop, and its kblack0610/audio#20 went to gh, "Could not resolve to a Repository" (au-33).
so_ref_forgejo() {
  local url host hosts fj='' gh=''
  if [[ "$1" == */*#* ]] && [ -n "$2" ]; then
    hosts=" $(so_forgejo_hosts) " || return 3
    while read -r _ url; do
      [ "$(url_repo "$url")" = "${1%#*}" ] || continue
      host=$(url_host "$url")
      if [ -n "$host" ] && [[ "$hosts" == *" $host "* ]]; then fj="$host/${1%#*}"
      elif [ -n "$host" ] && host_is_github "$host"; then gh=1; fi
    done < <(git -C "$2" config --get-regexp '^remote\..*\.url$' 2>/dev/null)
    if [ -n "$fj" ] && [ -z "$gh" ]; then printf '%s\n' "$fj"; return 0; fi
    if [ -z "$fj" ] && [ -n "$gh" ]; then so_forgejo_repo "$2" >/dev/null || { local rc=$?; [ "$rc" = 1 ] || return "$(( rc == 2 ? 2 : 3 ))"; }; return 1; fi
  fi
  if [[ "$1" == */*#* ]] && [ -z "$2" ]; then so_map_forgejo "${1%#*}"; return; fi
  so_forgejo_repo "$2"
}

# so_map_forgejo <owner/repo> -> HOST/OWNER/REPO when a tracker of the project map (project_map_file, from
# project-name.sh, which this lib sources) has that `forgejo` slug exactly, on its forges.forgejo
# host and that host is on so_forgejo_hosts; rc 1 otherwise (gh). Exact, and listed hosts only, as
# so_ref_forgejo matches remotes: case is the forge's mark.
so_map_forgejo() {
  local map out hosts
  declare -F project_map_file >/dev/null && map=$(project_map_file) && [ -f "$map" ] || return 1
  out=$(jq -er --arg r "$1" '(.forges.forgejo // "") as $h | select($h != "")
    | first((.trackers // {})[] | objects | select(.forgejo == $r)) | "\($h)/\($r)"' "$map" 2>/dev/null) || return 1
  hosts=$(so_forgejo_hosts) || return 3
  [[ " $hosts " == *" ${out%%/*} "* ]] || return 1
  printf '%s\n' "$out"
}

# so_forgejo_pages <repo> <path?query> <pages> -> the pages of a list, up to <pages>, each a JSON array on its own
# line; fails when a page cannot be read. Page 1 first, and when it is full the rest at once: one at a time,
# home-config's ten pages of pulls took 27 s of each reap that looked for a review item's PR (ar-9642). After so_forgejo_auth.
so_forgejo_pages() {
  local got rest p u="$2&limit=$SO_FORGEJO_PAGE&page="
  local -a urls=()
  got=$(so_forgejo_get "$1" "${u}1" 2>/dev/null) || return 1
  printf '%s\n' "$got"
  [ "$3" -gt 1 ] && [ "$(jq length <<<"$got" 2>/dev/null || echo 0)" -ge "$SO_FORGEJO_PAGE" ] || return 0
  for ((p = 2; p <= $3; p++)); do urls+=("$u$p"); done
  rest=$(fan_out 0 _so_forgejo_page "$1" -- "${urls[@]}" 2>/dev/null) || return 1
  printf '%s\n' "$rest"
}
# _so_forgejo_page <repo> <path?query> -> that page, its own line: one so_forgejo_pages job.
_so_forgejo_page() { so_forgejo_get "$1" "$2" && echo; }

# so_branch_prs <checkout> <branch> [sha] [since] -> a JSON array [{number, state, headRefOid, repo}] of the PRs (any
# state, oldest first) whose head is <branch>, read as so_pr_view reads: a checkout that lands on Forgejo
# (so_forgejo_repo) from its forge's API (gh sees only the GitHub mirror, which has none), else gh from the checkout. repo is owner/repo as
# a recorded pr: names it. Forgejo has no head filter, so its list is read newest first (SO_BRANCH_PR_PAGES
# pages, so_forgejo_pages) to the end, or bounded by since (below); its head.ref reads refs/pull/N/head once the branch is deleted (so_forgejo_pr), so a
# PR whose head is <sha> also counts then. Fails when the forge cannot be read: [] is "no such PR".
# It reads the forge live, never the PR store: dispatch asks it about a PR opened seconds ago (pr-state row).
# [since], an epoch (the committer date of <sha>), bounds a Forgejo read: the list comes most recently updated first
# and paging stops after the first page that reaches a PR last updated before since less SO_BRANCH_PR_SKEW. A PR
# whose head is <sha> was opened or pushed after that commit existed, so it is on a page read, and one opened
# seconds ago is on page 1. The run's start is no bound: a restarted run that pushes nothing new leaves its PR older.
# Read to the end, home-config's ten pages were read on every reap that looked for a review item's PR (ar-9665).
# fleet-dispatch store branch-pr (dispatch/takeover.rs) reads its item's PR through it.
SO_BRANCH_PR_PAGES=10
SO_BRANCH_PR_SKEW=3600   # covers clock skew between the committing host and the forge
so_branch_prs() {
  local repo prs page=1 got all='' rc=0 since more
  repo=$(so_forgejo_repo "$1") || rc=$?
  if [ "$rc" -ne 0 ] && [ "$rc" -ne 1 ]; then return 1
  elif [ "$rc" -eq 0 ]; then
    so_forgejo_auth "$repo" || return 1
    if [[ "${4:-}" =~ ^[0-9]+$ ]]; then
      since=$(($4 - SO_BRANCH_PR_SKEW))
      # One page at a time: the bound mostly ends the read on page 1, where so_forgejo_pages reads every page at once.
      while [ "$page" -le "$SO_BRANCH_PR_PAGES" ]; do
        got=$(so_forgejo_get "$repo" "pulls?state=all&sort=recentupdate&limit=$SO_FORGEJO_PAGE&page=$page" 2>/dev/null) || return 1
        all+="$got"$'\n'
        # A full page reads on unless it reaches since (a PR with no readable updated_at never does).
        # bounded: two numbers
        more=$(jq -r --argjson n "$SO_FORGEJO_PAGE" --argjson s "$since" "$JQ_EPOCH"'
          length >= $n and (([.[].updated_at | epoch? // empty] | min) // $s) >= $s' <<<"$got" 2>/dev/null) || return 1
        [ "$more" = true ] || break
        page=$((page + 1))
      done
    else
      all=$(so_forgejo_pages "$repo" "pulls?state=all" "$SO_BRANCH_PR_PAGES") || return 1
    fi
    jq -cse --arg b "$2" --arg sha "${3:-}" 'add // [] | [.[]
      | select(.head.ref == $b or ($sha != "" and (.head.ref | startswith("refs/pull/")) and .head.sha == $sha))
      | {number, state: (if .merged then "MERGED" elif .state == "open" then "OPEN" else "CLOSED" end),
         headRefOid: .head.sha, repo: .base.repo.full_name}] | sort_by(.number)' <<<"$all"
  else
    prs=$(cd "$1" && gh pr list --head "$2" --state all --json number,url,state,headRefOid 2>/dev/null) || return 1
    jq -ce '[.[] | {number, state, headRefOid, repo: (.url | capture("github.com/(?<r>[^/]+/[^/]+)/pull/").r)}] | sort_by(.number)' <<<"$prs"
  fi
}

# so_gh_pr_view <known> <N> <fields> <jq> [gh args] -- so_pr_view's gh read. Fails 3 when gh answers that
# the PR does not exist, so a caller does not wait on it as on a forge that did not answer: ar-77's pr:
# named kblack0610/dotfiles#802, and land_orphan waited on it silently on every pass (ar-4702). A repo gh
# cannot resolve is missing only when <known> is empty (so_repo_here): for a repo the fleet works in,
# GitHub says the same to a token that cannot see it. Else 1.
so_gh_pr_view() {
  local known=$1 err
  shift
  { err=$(gh pr view "$1" "${@:4}" --json "$2" -q "$3" 2>&1 >&3); } 3>&1 && return 0
  [[ "$err" != *"Could not resolve to a PullRequest"* ]] || return 3
  [ -n "$known" ] || [[ "$err" != *"Could not resolve to a Repository"* ]] || return 3
  return 1
}

# so_repo_remote <checkout> <owner/repo> -> the name of the remote of <checkout> that is that repo, on any host, in any case; rc 1 for none.
so_repo_remote() {
  local name
  [ -n "$1" ] || return 1
  for name in $(git -C "$1" remote 2>/dev/null); do
    [ "$(url_repo "$(git -C "$1" remote get-url "$name" 2>/dev/null)" | tr '[:upper:]' '[:lower:]')" != "${2,,}" ] || { echo "$name"; return 0; }
  done
  return 1
}

# so_repo_here <checkout> <owner/repo> -- a remote of <checkout> is that repo (so_repo_remote).
so_repo_here() { so_repo_remote "$@" >/dev/null; }

# so_pr_files [--lines] <owner/repo> <N> [checkout] [remote] -> every path PR <N> changes, a rename's old path too, one a line,
# with --lines each as `<lines added and deleted> TAB <path>` (`-` when the forge or git gives no count, a binary file),
# read on the PR's own forge (so_ref_forgejo, over the checkout given or so_pr_dir's): Forgejo's API when its repo
# there is exactly <owner/repo>, else so_gh_pr_files. so_ref_forgejo answers a ref no remote names with the repo the
# checkout lands on, where the same number is another PR, whose files would lock the wrong paths. Asked of GitHub
# alone, a home-config PR was a 404 and its item locked by task text (ar-11166).
# A failure's reason is on stderr for Forgejo, on stdout for GitHub (so_gh_pr_files). One try at a proxy refusal:
# fleet-dispatch reads a list per open PR in one pass and keeps the last one it had (fleet src/dispatch/locks.rs).
# Callers, through forge-pr files: fleet-dispatch's file locks (--lines, src/dispatch/locks.rs) and workflow-scope
# (src/dispatch/scope.rs).
so_pr_files() {
  local repo rc=0 lines='' verb=pr-files SO_FORGEJO_GATE_TRIES=1
  [ "${1:-}" != --lines ] || { lines=1 verb=pr-lines; shift; }
  repo=$(so_ref_forgejo "$1#$2" "${3:-$(so_pr_dir "$1#$2" "")}") || rc=$?
  [ "$rc" != 0 ] || [ "${repo#*/}" = "$1" ] || rc=1
  case $rc in
    0) fleet_forge "$verb" "$repo" "$2" ;;
    1) so_gh_pr_files ${lines:+--lines} "$@" ;;
    *) echo "the forge of $1#$2 could not be told (so_ref_forgejo rc $rc)" >&2; return 1 ;;
  esac
}

# so_gh_pr_files [--lines] <owner/repo> <N> [checkout] [remote] -> every path GitHub PR <N> changes, a rename's old
# path too, one a line (--lines: so_pr_files'). GitHub answers 422 "diff is taking too long to generate" (code not_available) for every page of a
# diff too big to render, so that one answer reads the same list from git in <checkout>: the base...head diff
# GitHub shows, both fetched from <remote> (origin by default). Any other failure fails, with the API's error body
# on stdout; a too-big diff with no checkout, a failed `gh pr view` and a failed git read fail the same way, each
# with a one-line reason on stdout, so a caller that logs the last line never logs an empty one. Why: a train
# carrying two rebuilt 1M-line scenes never landed (unity-core-playground #3231, 2026-11-24), a large workflows PR
# went unstamped (ar-8572), and its log line read "()" (ar-9057).
# Callers: so_pr_files, agent-land's gates (forge-pr gh-files), which know the PR's forge.
so_gh_pr_files() {
  local out oids base head diff err why cause lines='' pre='""'
  [ "${1:-}" != --lines ] || { lines=1; pre='(.additions + .deletions | tostring) + "\t"'; shift; }
  # stdout only: gh's stderr carries a hint even on success, and on a failure the API's error body is on stdout.
  out=$(gh api "repos/$1/pulls/$2/files" --paginate --jq ".[] | ($pre) as \$p | \$p + .filename, (.previous_filename // empty | \$p + .)") && { [ -z "$out" ] || printf '%s\n' "$out"; return 0; }
  case $out in *not_available*) ;; '') echo "gh api failed for $1#$2 with no error body on stdout"; return 1 ;; *) printf '%s\n' "$out"; return 1 ;; esac
  why="the diff of $1#$2 is too big for GitHub to list"
  [ -n "${3:-}" ] || { echo "$why and no checkout was given to read it from"; return 1; }
  err=$(mktemp) || { echo "$why and mktemp failed"; return 1; }
  oids=$(gh pr view "$2" -R "$1" --json baseRefOid,headRefOid -q '.baseRefOid + " " + .headRefOid' 2>"$err") && read -r base head <<<"$oids" && [ -n "$base" ] && [ -n "$head" ] ||
    { echo "$why, and gh pr view gave no base and head to read it from $3: $(tail -n 1 "$err")"; rm -f "$err"; return 1; }
  cause=$(repo_fetch "$3" 0 "${4:-origin}" "$base" "$head" 2>/dev/null) ||
    { echo "$why, and git fetch in $3 failed: $cause"; rm -f "$err"; return 1; }
  # A success keeps its stderr to itself: a huge diff warns about skipped rename detection.
  # --numstat --no-renames lists a rename as its two paths, each counted.
  local stat=(--name-status -M)
  [ -z "$lines" ] || stat=(--numstat --no-renames)
  diff=$(git -C "$3" diff "${stat[@]}" "$base...$head" 2>"$err") ||
    { echo "$why, and git diff $base...$head in $3 failed: $(tail -n 1 "$err")"; rm -f "$err"; return 1; }
  rm -f "$err"
  [ -z "$diff" ] && return 0
  if [ -n "$lines" ]; then
    awk -F'\t' '{ print ($1 == "-" ? "-" : $1 + $2) "\t" $3 }' <<<"$diff"
  else
    awk -F'\t' '{ print $NF } $1 ~ /^R/ { print $2 }' <<<"$diff"
  fi
}

# so_pr_dir <pr ref> [project] -> the checkout a recorded PR's repo lives in, for so_pr_view: the repo
# an <owner>/<repo>#<N> ref names, through the project map (one project spans repos: agent-runtime
# lands in .dotfiles, .dotfiles-private and home-config), else, for a bare number, the project's own.
# A mapped checkout none of whose remotes has the ref's repo name prints nothing, so the ref is read
# with gh -R: the map gives a project one checkout, and a sibling repo's ref read there got a
# same-numbered PR from that checkout's forge (ar-6805). The name alone, since a GitHub mirror's owner
# may differ from Forgejo's (so_pr_view). Needs project-name.sh, which this lib sources.
so_pr_dir() {
  local dir repo
  [[ "$1" =~ ^[^/]+/([^/#]+)#[0-9]+$ ]] || { [ -z "$2" ] || project_repo_path "$2"; return; }
  repo=${BASH_REMATCH[1],,}
  dir=$(project_repo_path "$(project_of_repos_json "${BASH_REMATCH[1]}" | jq -r '.[]')")
  [ -n "$dir" ] || return 0
  ! so_dir_repo "$dir" "$repo" || printf '%s\n' "$dir"
}

# so_dir_repo <dir> <repo name> -- one of <dir>'s remotes is the repo <repo name> (lowercase, no owner: so_pr_dir); rc 1
# when <dir> has a remote URL to read and none is, rc 2 when it has none (no checkout there, no remote, no URL read).
so_dir_repo() {
  local r u rc=2
  for r in $(git -C "$1" remote 2>/dev/null); do
    u=$(git -C "$1" remote get-url "$r" 2>/dev/null); [ -n "$u" ] || continue
    rc=1 r=$(url_repo "$u") r=${r,,}
    [ "${r##*/}" != "$2" ] || return 0
  done
  return "$rc"
}

# so_forgejo_repo CHECKOUT - HOST/OWNER/REPO of the Forgejo remote CHECKOUT lands on, by so_forge_remote,
# the rule agent-land opens and lands PRs by: the mirror marker, or an origin on a listed host (home-config's
# remote is `forgejo`, its origin the GitHub mirror). The PR readers use it, so a PR is read on the forge it
# landed on. rc 1: it lands on GitHub, or no checkout was named. rc 2: Forgejo-canonical, but no remote is on
# a listed host.
so_forgejo_repo() {
  local r
  [ -n "$1" ] || return 1
  r="$(so_forge_remote "$1")" || return
  printf '%s\n' "${r#* }"
}

# so_forgejo_auth HOST/OWNER/REPO - may the token go to this repo's host, and is it read? Sets
# SO_FORGEJO_TOKEN (once per process, from forgejo-token; fleet_forge hands it to every later call) and,
# on a failure, SO_FORGEJO_ERR (rc 1 = no token or the read failed, rc 2 = the host is not listed).
so_forgejo_auth() {
  local out rc=0
  out=$(fleet_forge auth "$1" 2>&1) || rc=$?
  if [ "$rc" -eq 0 ]; then SO_FORGEJO_TOKEN=$out; else SO_FORGEJO_ERR=$out; fi
  return "$rc"
}

# so_forgejo_get HOST/OWNER/REPO PATH [CURL ARG...] - one authed API call; on an HTTP error it fails and
# still prints the body, which carries Forgejo's reason (.message). A plain-text 403 "Forbidden" is the
# proxy in front (the CrowdSec bouncer), so the call is sent again with doubling waits, and still
# refused, stderr names the proxy (agent-core forge/api.rs Client::get; agent-land's net_error matches
# its "the proxy in front of Forgejo refused").
so_forgejo_get() { fleet_forge get "$@"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
