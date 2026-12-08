# shellcheck shell=bash
# agent-queue lib/glue.sh: The bash the Rust hold evaluator runs as a program (`agent-queue glue`): the forge read, the checkout a PR maps to, and the rbw listing, until the forge client is ported (plan P43).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# stack_same_checkout <PR ref> <project> -- rc 1 when the PR lives in a repo whose checkout is not the
# project's own: the dependent's worktree is cut in its project's checkout, which holds no commit of
# that PR, so dispatch's start failed on it every pass and the kick runner read red (ar-5124: hc-956
# after hc-955's PR in .dotfiles). The project is the item's, or the add under way's (AQ_ADD_PROJECT); a
# board-row gate (cmd_gate after/<row>) knows none, and the item it promotes is held by this check.
# Unresolved on either side counts as the same: the old behaviour.
# Glue: hold_for runs it (`glue same-checkout`) for a stack it found; a validate item skips it, as
# fleet-dispatch's stack_base cuts its worktree in the PR's repo instead (ar-2940).
stack_same_checkout() {
  local repo proj pdir odir
  [[ "$1" =~ ^[^/]+/([^/#]+)#[0-9]+$ ]] && [ -n "${2-}" ] || return 0
  repo="${BASH_REMATCH[1]}"
  proj="$(project_of_repos_json "$repo" | jq -r '.[]' 2>/dev/null)" && [ -n "$proj" ] || return 0
  pdir="$(project_repo_path "$proj")"; odir="$(project_repo_path "$2")"
  [ -z "$pdir" ] || [ -z "$odir" ] || [ "$pdir" = "$odir" ]
}

# cmd_glue <probe> <arg>... -- the shared bash the hold evaluator runs as a program, until the forge client
# is ported (plan P43): `pr-state <ref>` (so_pr_view: a Forgejo-canonical repo from Forgejo's API, else gh;
# empty when it cannot say), `same-checkout <ref> <project>` (stack_same_checkout's exit) and `rbw-listing`.
cmd_glue() {
  # gate: none
  case "${1-}" in
    pr-state) [ $# -eq 2 ] && so_pr_view "$2" "$(so_pr_dir "$2")" state .state ;;
    same-checkout) [ $# -eq 3 ] && stack_same_checkout "$2" "$3" ;;
    rbw-listing) [ $# -eq 1 ] && rbw_listing ;;
    *) die "usage: agent-queue glue pr-state <ref> | same-checkout <ref> <project> | rbw-listing" ;;
  esac
}

# rbw_listing -> "listed" then rbw's folder/name list, or why it could not be read (src/queue/hold.rs rbw_pending). Read-only: only
# `rbw unlocked` and `rbw list --fields folder,name`, never get, unlock or sync (Auth-State Safety). Glue: hold_for runs it. It reads
# where the vault is, the tools lease holder (fleet_tools_host): here when this machine holds that lease,
# else over the one ssh path to it (fleet_host_run), one call for both reads. The fleet lease holder that
# runs dispatch may have no rbw at all: razer-laptop read every rbw gate as locked, so none could clear (ar-7769).
rbw_listing() {
  local host out rc=0 at="" script
  # shellcheck disable=SC2016 # $1 (the rbw) and $2 (the timeout) are the script's own arguments, wherever it runs
  script='timeout "$2" "$1" unlocked </dev/null >/dev/null 2>&1 || exit 3
timeout "$2" "$1" list --fields folder,name </dev/null 2>/dev/null || exit 4'
  # shellcheck source=../lib/fleet-hosts.sh
  declare -F fleet_tools_host >/dev/null || . "${FLEET_HOSTS_LIB:-$AQ_BIN/../lib/fleet-hosts.sh}"
  host=$(fleet_tools_host) || { echo "rbw not read: no machine is known to hold the tools lease, where rbw is (fleet-lease status --lease tools)"; return; }
  if [ -z "$host" ]; then
    out=$(sh -c "$script" rbw-list "$AQ_RBW" "$AQ_RBW_TIMEOUT_S") || rc=$?
  else
    at=" on $host"
    # The holder's own rbw, from its PATH: AGENT_QUEUE_RBW names a binary on this machine.
    fleet_host "$host" >/dev/null || { echo "rbw not read: $host, the tools lease holder, is not in the fleet roster ($FLEET_HOSTS_GROUP)"; return; }
    out=$(fleet_host_run "$host" sh -c "$script" rbw-list rbw "$AQ_RBW_TIMEOUT_S" 2>/dev/null) || rc=$?
  fi
  case "$rc" in
    0) printf 'listed\n%s\n' "$out" ;;
    3) echo "rbw locked or missing$at" ;;
    4) echo "rbw list failed$at" ;;
    255) echo "rbw not read: $host, the tools lease holder, did not answer (ssh exit 255)" ;;
    *) echo "rbw not read$at (exit $rc)" ;;
  esac
}
