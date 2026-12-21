# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# origin-repo.sh - the one parse of a checkout's origin URL into <owner>/<repo>, for every script
# that asks gh (or a cache keyed by repo) about a checkout: agent-land, fleet-sessions,
# credit-backfill, session-outcomes.sh, fleet-bench, fleet-dispatch and tmux/worktree.sh. Pinned by
# tests/unit/origin_repo.bats.
# And the one test of which forge is a checkout's canonical one (fleet-dispatch, fleet-bench),
# and the one way a headless runner reaches a GitHub origin (github_over_https) or a worker a Forgejo
# one with its bot token (so_forgejo_git_env: wt, agentctl-wave-roll), both at once for one command
# (host_creds: wt, dotfiles-autopull), the one fetch of wt and agent-land (repo_fetch), and the remote a
# checkout lands on, so_forge_remote (agent-land, project-map, fleet-dispatch, project-stage-check).
# The forge rules (forge_*, so_forgejo_hosts, so_forge_remote) are one-line calls of
# fleet-forge (fleet_forge), found beside this file, so they answer only where it is sourced from disk,
# never from text sent to a worker.
# And the one rule for where a moved GitHub repo lives now, repo_moved (fleet-bench, session-outcomes).
# And the one reader of a checkout's place in its repo: main_checkout (its main checkout, the same
# from a linked worktree) and is_linked_checkout (whether it is a linked worktree). tmux/worktree.sh
# (wt_main_repo, wt_is_linked), tmux/worlds.sh, agent-ask, dotfiles-autopull, fleet-bench,
# fleet-dispatch and fleet-worker-panel.sh read them here. fleet-worker-panel.sh runs on a worker
# from text, so fleet_host_panel sends this file ahead of it.

# origin_repo <dir> [host] -> <owner>/<repo> of <dir>'s origin remote: the URL's last two path
# parts, trailing slashes and .git dropped, so https://host/o/r(.git)(/), git@host:o/r.git and
# ssh://git@host:port/o/r.git all give o/r. Nothing and rc 1 when <dir> is empty or has no
# origin, or when [host] is given and the origin's host is not it (case-insensitive). <dir> is
# required: `git -C ""` reads the current directory, which would answer for the wrong checkout.
origin_repo() {
  local url
  [ -n "${1:-}" ] || return 1
  url=$(git -C "$1" remote get-url origin 2>/dev/null) && [ -n "$url" ] || return 1
  [ -z "${2:-}" ] || [ "$(url_host "$url")" = "${2,,}" ] || return 1
  url_repo "$url"
}

# url_repo <url> -> <owner>/<repo> of a remote URL, as origin_repo reads it.
url_repo() { sed -E 's#/+$##; s#\.git$##; s#.*[/:]([^/:]+/[^/:]+)$#\1#' <<<"$1"; }

# main_checkout <dir> -> the MAIN checkout of the repo containing <dir>, rc 1 for none.
#
# Via --git-common-dir, so it gives the same answer from inside a linked worktree as from the main
# one: `wt new` run inside `dotfiles-agent-1` must cut `dotfiles-agent-2`, not
# `dotfiles-agent-1-agent-1`. A submodule's common dir is <super>/.git/modules/<name>, whose
# core.worktree names its checkout; a bare repo has none. The probe is needed: --git-dir with no
# core.worktree takes the cwd as the toplevel. A deinitialised submodule keeps core.worktree, so the
# checkout must still exist.
main_checkout() {
  local common top
  common=$(git -C "${1:-.}" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 1
  case "$common" in
  */.git) printf '%s\n' "${common%/.git}" ;;
  *)
    git --git-dir="$common" config --get core.worktree >/dev/null 2>&1 || return 1
    top=$(git --git-dir="$common" rev-parse --show-toplevel 2>/dev/null) && [ -d "$top" ] || return 1
    printf '%s\n' "$top"
    ;;
  esac
}

# is_linked_checkout <dir> -- rc 0 only inside a LINKED worktree. In a main checkout (a submodule's
# too) --git-dir and --git-common-dir are the same path; in a linked one --git-dir is
# <common>/worktrees/<name>. The guard that stops `reap` ever pointing at a main checkout. rc 1 for
# a directory outside any repo.
is_linked_checkout() {
  local gitdir common
  { read -r gitdir && read -r common; } < <(git -C "${1:-.}" rev-parse --path-format=absolute --git-dir --git-common-dir 2>/dev/null)
  [ -n "${gitdir:-}" ] && [ -n "${common:-}" ] && [ "$gitdir" != "$common" ]
}

# origin_host <dir> -> the host of <dir>'s origin remote, lower-cased (url_host); nothing for a
# path origin, and rc 1 with no origin.
origin_host() {
  local url
  url=$(git -C "$1" remote get-url origin 2>/dev/null) && [ -n "$url" ] || return 1
  url_host "$url"
}

# url_host <url> -> the host of a remote URL, lower-cased: the authority, then past any
# user:password@ (an @ may be in the password), then before a port or the scp form's `:path`.
url_host() {
  local host=${1#*://}
  host=${host%%/*} host=${host##*@} host=${host%%:*}
  printf '%s\n' "${host,,}"
}

# host_is_github <host> -- exit 0 when <host> may serve a GitHub repo: github.com, ssh.github.com or a
# github.com-<name> ssh alias, or no host at all (a path origin). The one list of them.
host_is_github() { case "${1,,}" in ''|github.com|ssh.github.com|github.com-*) return 0 ;; *) return 1 ;; esac; }

# origin_on_github <dir> -- exit 0 when <dir>'s origin may be a GitHub repo (host_is_github). rc 1 for
# any other host, or no origin.
origin_on_github() {
  local host
  host=$(origin_host "$1") || return 1
  host_is_github "$host"
}

# store_name <host> <owner/repo> -> the PR store's key of a repo (`schedules-sync repos`): owner/repo on
# GitHub (host_is_github), host/owner/repo anywhere else. The one host rule: git-release.sh,
# credit-backfill, fleet-sessions and agent-land all build the key through it. A Forgejo host that is
# an alias of the store's is mapped by so_store_key (session-outcomes.sh), the caller's step.
store_name() { if host_is_github "$1"; then printf '%s\n' "$2"; else printf '%s/%s\n' "${1,,}" "$2"; fi; }

# origin_store_name <dir> -> store_name of <dir>'s origin remote; nothing and rc 1 with no origin.
origin_store_name() {
  local repo host
  repo=$(origin_repo "$1") && host=$(origin_host "$1") || return 1
  store_name "$host" "$repo"
}

# fleet_forge <verb> [args...] -- the Forgejo client, one copy of its rules: the fleet crate's
# fleet-forge bin over agent-core's forge module (its verbs: .local/src/fleet/src/forge.rs). Every
# function below is one call of it. The env seams it reads are exported to it here, since callers set
# them as plain variables: SO_FORGEJO_HOSTS, AGENTCTL_CONF_DIR, FORGE_STATE_DIR, SO_CURL, SO_RBW,
# SO_FORGEJO_ENTRY, SO_FORGEJO_GATE_WAIT and SO_FORGEJO_GATE_TRIES (a local 1 tries a proxy refusal
# once). A token so_forgejo_auth already read (SO_FORGEJO_TOKEN) goes on its stdin, never into an
# environment. A link dotfiles-autopull has not built yet exits 127,
# and says so (fleet-node ready names it too). A caller that branches on a rule's exit code treats a code
# the rule does not name (127 unbuilt, 64 usage) as a failure, never as its "no": read as "not Forgejo",
# an unbuilt client sent home-config's work to its GitHub mirror (wt_trunk_remote, ar-3218).
# Each process reads its own token: one from the environment never skips so_forgejo_auth's host check. It
# starts empty here, in the file that reads it, so a lib loaded on first call (agent-queue's lazy_lib)
# cannot read it before forge-pr.sh loads (ar-10310).
SO_FORGEJO_TOKEN=""
fleet_forge() (
  bin="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/fleet-forge"
  [ -x "$bin" ] || { echo "fleet-forge is not built at $bin: cargo build --release --manifest-path ${bin%/bin/fleet-forge}/src/fleet/Cargo.toml (dotfiles-autopull builds it)" >&2; exit 127; }
  export SO_FORGEJO_HOSTS AGENTCTL_CONF_DIR FORGE_STATE_DIR SO_CURL SO_RBW SO_FORGEJO_ENTRY SO_FORGEJO_GATE_WAIT SO_FORGEJO_GATE_TRIES
  # A pipe, never a here-string: bash before 5.1 writes a here-string to a temp file.
  exec "$bin" "$@" < <(printf '%s\n' "${SO_FORGEJO_TOKEN-}")
)

# forge_ready -- exit 0 when fleet-forge answers; else its own message on stderr and its code (127:
# unbuilt). A tool that steers by many forge answers checks it once first (fleet-dispatch, the canary
# matrix), so an unbuilt client stops the tool rather than reading as "not Forgejo".
forge_ready() { fleet_forge hosts >/dev/null; }

# repo_moved <owner/repo> [listed] -> the slug GitHub answers now for a repo that moved (renamed or
# transferred); rc 1 when it did not move (or GitHub has no such repo), rc 2 when GitHub cannot be
# read and no kept move answers. The one move rule: fleet-bench (its review, the moved-map and ci-moved ops
# in src/bench/native/review.rs, through `forge-pr moved`) and session-outcomes (cmd_run_pr_repos) all follow it, since a record keeps a repo's slug
# from when it was written and the run ledger and PR store list only the current one.
# A move is kept under $XDG_CACHE_HOME/repo-moved for 30 days, a "not moved" never (the
# repo's next move would make it wrong). A repo can move again (.dotfiles moved twice on
# 2026-12-08), so a kept answer is followed a few hops; GitHub's own answer is current, so it ends
# the walk. [listed], a JSON array of lowercased slugs, ends it at the first kept slug it names.
repo_moved() {
  local dir="${XDG_CACHE_HOME:-$HOME/.cache}/repo-moved" to=$1 next key file tmp hop moved=1
  # mechanism: a kept move only saves a GitHub call, so one past a month is asked again; dropped before
  # any read, so an old answer is never followed
  [ ! -d "$dir" ] || find "$dir" -maxdepth 1 -type f -mtime +30 -delete 2>/dev/null || true
  # bounded: a repo moved more than four times keeps the slug of its fourth kept move
  for hop in 1 2 3 4; do
    [ "$hop" = 1 ] || [ -z "${2:-}" ] || ! jq -e --arg r "${to,,}" 'index($r)' <<<"$2" >/dev/null || break
    key=${to,,} && file="$dir/${key//\//_}"
    if [ -s "$file" ]; then
      next=$(<"$file") && to=$next moved=0 && continue
    fi
    if ! next=$(gh api "repos/$to" --jq .full_name 2>&1); then
      # a 404 is a repo GitHub does not have, so no move; any other failure is no answer (ar-9067)
      [ "$moved" = 0 ] || [[ "$next" == *"HTTP 404"* ]] || return 2
      break
    fi
    [ -n "$next" ] && [ "${next,,}" != "${to,,}" ] || break
    { mkdir -p "$dir" && tmp=$(mktemp "$file.XXXXXX") && printf '%s\n' "$next" > "$tmp" && mv "$tmp" "$file"; } 2>/dev/null || true
    to=$next moved=0
    break
  done
  [ "$moved" = 0 ] && [ "${to,,}" != "${1,,}" ] || return 1
  printf '%s\n' "$to"
}

# forge_marked <checkout> -- exit 0 when the checkout commits the mirror workflow, the marker that
# says Forgejo is the repo's canonical forge (home-config), whether or not failover is on: in its
# working tree, or on a fetched default branch of a non-GitHub remote (gungan-speak#16, hc-1694).
# forge-guard.py's canonical() is the same rule.
forge_marked() { fleet_forge marked "$1"; }

# forge_repo_name <checkout> -> the repo's name on its GitHub mirror (the key of its failover state),
# else the main checkout's directory name. forge-guard.py's repo_name is the same rule.
forge_repo_name() { fleet_forge repo-name "$1"; }

# forge_failover_file <checkout> -> the path of the repo's failover state file. Its one writer is
# forge-failover; it exists exactly while the repo lands on GitHub.
forge_failover_file() { fleet_forge failover-file "$1"; }

# forge_failover_on <checkout> -- exit 0 while forge-failover has the repo landing on GitHub.
forge_failover_on() { fleet_forge failover-on "$1"; }

# forge_canonical <checkout> -- exit 0 when the repo's canonical forge is Forgejo: it commits the
# mirror workflow and forge-failover is not on. With failover on, every reader (agent-land,
# forge-guard, fleet-dispatch, project-map) sees a GitHub repo.
forge_canonical() { fleet_forge canonical "$1"; }

# so_forgejo_hosts - the Forgejo hosts a lookup may send the token to, space-separated, no newline:
# SO_FORGEJO_HOSTS when set (even empty), else the private nightly-measure runner conf's. A host
# comes from transcript text, so one not listed is never called.
so_forgejo_hosts() { fleet_forge hosts; }

# so_forge_remote CHECKOUT - the forge CHECKOUT lands on, the one rule agent-land and `project-map
# forges` share: "<remote> HOST/OWNER/REPO" when it is Forgejo (its checkout commits the mirror
# marker, forge_canonical, or its origin is on a host so_forgejo_hosts lists). rc 1: GitHub (or any
# other origin). rc 2: Forgejo-canonical, but no remote is on a listed host.
so_forge_remote() { fleet_forge forge-remote "$1"; }

# github_over_https -- route this process's git traffic for github.com over HTTPS, so the gh
# credential helper (its token is in ~/.config/gh/hosts.yml, readable with nobody logged in)
# authenticates instead of an ssh-agent key. A runner's boot catch-up starts before any login
# loads a key: on 2026-11-17 07:40 trader-research-sync and skill-toggle both failed `git fetch`
# with `Permission denied (publickey)`. It appends to GIT_CONFIG_COUNT, so it keeps any env config
# already set and the checkout's remote stays as it is. Per runner, not in agentctl@.service: the
# gh token has no `workflow` scope, so a push of a workflow file over HTTPS is refused.
github_over_https() {
  local n=${GIT_CONFIG_COUNT:-0} from
  for from in git@github.com: ssh://git@github.com/ ssh://git@github.com:22/; do
    export "GIT_CONFIG_KEY_$n=url.https://github.com/.insteadOf" "GIT_CONFIG_VALUE_$n=$from"
    n=$((n + 1))
  done
  export GIT_CONFIG_COUNT=$n GIT_TERMINAL_PROMPT=0
}

# fetch_no_recurse -- every git fetch of this process reads the superproject only (agent-land). A clone that registers a submodule it never
# populated (a sparse or blobless one) made `git fetch` die with "Could not access submodule" (ar-7889, hp-victus,
# unity-core-playground); the one place agent-land reads a submodule, pin_gate, fetches inside it itself. Appends to
# GIT_CONFIG_COUNT, as github_over_https does, so it is set once for every fetch instead of a flag on each.
fetch_no_recurse() {
  local n=${GIT_CONFIG_COUNT:-0} # mechanism: git's env-config index, appended to
  export "GIT_CONFIG_KEY_$n=fetch.recurseSubmodules" "GIT_CONFIG_VALUE_$n=false"
  export GIT_CONFIG_COUNT=$((n + 1))
}

# gh_has_token -- true when gh holds a GitHub token here, so git can go over HTTPS with it.
gh_has_token() { command -v gh >/dev/null 2>&1 && gh auth token >/dev/null 2>&1; }

# host_creds <command> [args...] -- run one git command over the credentials this host holds, in a
# subshell so nothing after it inherits them. A headless caller has no ssh-agent key loaded: dispatch
# starts wt over ssh on a worker (and on the workstation from the lease holder), and a fetch or
# submodule clone over git@github.com failed with "Permission denied (publickey)" and the session was
# cut off a stale local trunk (ar-3218). dotfiles-autopull's fetch failed the same way outside
# agent-land, so a merge was not made live (ar-7632). GitHub goes over HTTPS with gh's token
# (github_over_https) where gh holds one (hp-victus has none, and its ssh stays as it was); a listed
# Forgejo host gets the worker's bot token (so_forgejo_git_env). Every network git call in wt goes
# through this, and so does every checkout (switch, worktree add, restore): in a partial clone
# (unity-core-playground on the workstation is blob:none) a checkout fetches the blobs it lacks from
# the promisor remote, and over ssh with no agent the recycle failed (ar-3218, 2026-12-02).
# A Forgejo helper that cannot be set (an unbuilt fleet-forge) is said on stderr and the command still
# runs: its Forgejo fetch fails on its own, while a GitHub one, dotfiles-autopull's fetch of the commit
# that builds fleet-forge included, goes through. Stopping there kept a worker off that commit for good.
host_creds() {
  (! gh_has_token || github_over_https
    so_forgejo_git_env || echo "host_creds: no Forgejo credential helper (rc $?), so a Forgejo remote will fail" >&2
    "$@")
}

# repo_fetch <dir> <secs> <fetch-arg>... -- the one git fetch of wt and agent-land: `git fetch <fetch-arg>...`
# in <dir>, killed after <secs> (0: no bound). It runs over the caller's credentials: wt wraps it in host_creds, and
# agent-land sets its own for the whole process (github_over_https, so_forgejo_auth).
# Fetches of one repo take turns on fetch-<repo>.lock in wt's lock dir, <repo> named from the git dir all its
# worktrees share, as wt names a repo, so a fetch in one worktree waits on any other. A fetch that still lost a
# ref-lock race ("cannot lock ref ... is at X but expected Y"; with no flock, macOS, nothing takes turns) runs
# once more, which reads the new value and fetches the rest (ar-3220). Why: `wt new` lets the repo lock go at its
# slot claim, so a dispatch round runs several fetches at once and four lost the race twice (ar-4935), and
# agent-land's raw fetches beside them failed a landing of #5917 on "cannot lock ref" (2026-12-15, ar-9875).
# On a failure it prints git's cause, its first fatal: or error: line (else its last line: a refused key, a 401,
# no route, a timeout), and returns 1. A fetch that succeeds prints nothing and passes any warning git printed
# on to stderr. git gets fd 9 closed, so a detached auto-gc it spawns does not hold the turn. A turn not had in
# REPO_FETCH_LOCK_WAIT seconds (120, wt's own fetch bound, so only a fetch with no bound or a hung one holds it
# longer) is skipped with a note on stderr, and the fetch runs as with no flock: a stalled fetch elsewhere never
# stalls a landing.
repo_fetch() {
  local dir="$1" secs="$2" err rc name lockdir bound=()
  local wait=${REPO_FETCH_LOCK_WAIT:-120} # mechanism: past it the fetch runs anyway, so it rejects nothing
  shift 2
  [ "$secs" = 0 ] || bound=(timeout "$secs")
  name=$(git -C "$dir" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || name=$dir
  name=${name%/}
  name=${name%/.git}
  name=${name##*/}
  name=${name#.}
  name=${name//./_} # wt_repo_name's rule (panel_session_name)
  lockdir=${WT_LOCK_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/wt}
  mkdir -p "$lockdir" 2>/dev/null
  {
    ! command -v flock >/dev/null 2>&1 || flock -w "$wait" 9 ||
      echo "repo_fetch: no turn on fetch-$name.lock in ${wait}s, so $dir fetches without one" >&2
    for _ in 1 2; do
      rc=0
      err=$("${bound[@]}" git -C "$dir" fetch -q "$@" 2>&1 >/dev/null 9>&-) || rc=$?
      if [ "$rc" -eq 0 ]; then
        [ -z "$err" ] || printf '%s\n' "$err" >&2
        return 0
      fi
      case "$err" in *'cannot lock ref'*'but expected'*) ;; *) break ;; esac
    done
    if [ "$rc" -eq 124 ]; then
      echo "timed out after ${secs}s"
    else
      printf '%s\n' "$err" | awk '/^(fatal|error):/ && f == "" { f = $0 } NF { l = $0 } END { print (f != "" ? f : l) }'
    fi
    return 1
  } 9>"$lockdir/fetch-$name.lock"
}

# so_forgejo_git_env - on a fleet worker, have this process's git answer each so_forgejo_hosts host
# with the worker's bot token (forgejo-token), for the clones and fetches a checkout's own config
# never reaches: a submodule clone reads only the global config, so the repo-local helper home-config
# role fleet-worker sets on its clones does not answer there. On razer-laptop every
# unity-core-playground recycle failed on External/asset-library, "could not read Username"
# (2026-11-29, ar-3218). The empty value first drops the global `store` helper, so the token is never
# saved to ~/.git-credentials, the role's own reason. Nothing without the worker's token file: the
# workstation's store answers, and forgejo-token's rbw fallback is no source for a headless git, so
# the helper turns it off. Appends to GIT_CONFIG_COUNT, as github_over_https does. Forgejo takes the
# token whatever the username. Fails, with so_forgejo_hosts's code, when the hosts cannot be read (an
# unbuilt fleet-forge); host_creds says so and runs git anyway, so a GitHub fetch still pulls the fix.
so_forgejo_git_env() {
  [ -s "${FORGEJO_TOKEN_FILE:-$HOME/.config/forgejo/token}" ] || return 0
  local n=${GIT_CONFIG_COUNT:-0} host hosts helper bin # mechanism: git's env-config index, appended to
  hosts=$(so_forgejo_hosts) || return
  bin="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/forgejo-token"
  bin="'${bin//\'/\'\\\'\'}'"   # git runs the helper under sh: single quotes, never bash's $'..'
  helper="!f() { [ \"\$1\" = get ] || return 0; t=\$(FORGEJO_TOKEN_RBW=false $bin) || return 1;"
  helper+=" printf 'username=token\\npassword=%s\\n' \"\$t\"; }; f"
  for host in $hosts; do
    export "GIT_CONFIG_KEY_$n=credential.https://$host.helper" "GIT_CONFIG_VALUE_$n="
    n=$((n + 1))
    export "GIT_CONFIG_KEY_$n=credential.https://$host.helper" "GIT_CONFIG_VALUE_$n=$helper"
    n=$((n + 1))
  done
  export GIT_CONFIG_COUNT=$n GIT_TERMINAL_PROMPT=0
}
