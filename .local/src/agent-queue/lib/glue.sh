# shellcheck shell=bash
# agent-queue lib/glue.sh: the bash the Rust side runs as a program (cmd_glue): the forge read, the rbw listing, and the PR
# and session probes of the native add, and the class mix config (class_cfg) the native listings and mix read.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# pr_listed_open <owner/repo#N> <checkout> -> the list file, when the PR is in its repo's open-PR list,
# which gh reads once per repo per AQ_PR_TTL into $AQ_PR_CACHE/_open_<owner>_<repo>. Only a ref so_ref_forgejo reads on gh
# (rc 1) is listed; a Forgejo one is read alone as before. A failed read caches "unread", which names no
# PR, so every PR falls to its own read and nothing is answered wrong. Why: one `pr view` per held PR
# per TTL was 723 calls/h on the App (2026-12-08), which ran its 5,000 out and spilled onto the
# human's token.
pr_listed_open() {
  local ref="$1" repo l tmp rc=0
  [[ "$ref" =~ ^[^/]+/[^/#]+#[0-9]+$ ]] || return 1
  so_ref_forgejo "$ref" "$2" >/dev/null 2>&1 || rc=$?
  [ "$rc" -eq 1 ] || return 1
  repo="${ref%#*}"
  l="$AQ_PR_CACHE/_open_${repo//\//_}"
  if [ ! -f "$l" ] || [ $(( $(date +%s) - $(stat -c %Y "$l") )) -ge "$AQ_PR_TTL" ]; then
    mkdir -p "$AQ_PR_CACHE" || return 1
    if [ -f "$l" ] && [ -n "${AQ_PR_STALE_OK:-}" ] && command -v flock >/dev/null 2>&1; then pr_list_refresh_bg "$repo" "$l"
    else pr_list_refresh "$repo" "$l" || return 1; fi
  fi
  grep -qx "${ref##*#}" "$l" && printf '%s\n' "$l"
}

# pr_list_refresh <owner/repo> <list file> [keep] -> rewrite the repo's open-PR list from gh (a failed read caches "unread"; with `keep` and a list already there, it keeps that list and renews its date instead).
pr_list_refresh() {
  local tmp
  tmp="$(mktemp "$2.XXXXXX")" || return 1
  if gh pr list -R "$1" --state open --limit 1000 --json number -q '.[].number' > "$tmp" 2>/dev/null; then mv -f "$tmp" "$2"
  elif [ -n "${3:-}" ] && [ -f "$2" ]; then rm -f "$tmp"; touch "$2"   # background: keep the last good list for another TTL, not "unread" (every PR read alone)
  else echo unread > "$tmp"; mv -f "$tmp" "$2"; fi
}

# pr_list_refresh_bg <owner/repo> <list file> -> the same refresh, detached, one at a time per list (flock -n): a page read
# (`agent-queue list --cached`) answers from the list it has, however stale, and the next read sees the new one. Detached with
# its fds closed so a caller reading our stdout through a pipe never waits on gh. Why: a cold list was 7.9 s of a project page
# that opens in under 2 s (ar-9980).
pr_list_refresh_bg() {
  ( flock -n 9 || exit 0; pr_list_refresh "$1" "$2" keep ) 9>"$2.lock" >/dev/null 2>&1 </dev/null &
  disown 2>/dev/null || :
}

# class_cfg [--mix] -> AQ_CLASSES on one line: a class list, a window_days of whole days (default 7)
# a lag_places, when set, of a number not below 0, and a min_live per class, when set, of a whole number not below 0. Plain, it is the order's config and needs
# `on: true`; --mix (agent-queue mix) takes it on or off and also needs a starve_days of whole days
# (default 3) inside the window. Only mix checks starve_days, so
# a bad watch setting never turns the order off. Any other file fails, printing nothing (a file that is not
# JSON: jq's error). `on` is the setting classes.on: the file's value, or a live `settings set classes.on` laid
# over it (settings_json_overlay), whose malformed row fails it too, named on stderr.
class_cfg() {
  local doc
  [ -r "$AQ_CLASSES" ] && doc=$(settings_json_overlay classes "$AQ_CLASSES") || return 1
  # bounded: the literal true or false
  jq -ce --argjson mix "$([ "${1:-}" = --mix ] && echo true || echo false)" 'def days: type == "number" and . >= 1 and . == floor;
    select(($mix or .on == true) and (.classes | type) == "array" and (.classes | length) > 0 and (.window_days // 7 | days)
      and (.lag_places == null or (.lag_places | type == "number" and . >= 0))
      and all(.classes[]; .min_live == null or (.min_live | type == "number" and . >= 0 and . == floor))
      and (($mix | not) or ((.starve_days // 3 | days) and (.starve_days // 3) <= (.window_days // 7))))' \
    <<<"$doc" 2>/dev/null
}

# cmd_glue <probe> <arg>... -- the shared bash the Rust side runs as a program: the hold evaluator (hold_run passes it as
# --glue) until the forge client is ported (plan P43), and the native add verb (fleet src/queue/add.rs) until the tmux and host
# probes are. `pr-state <ref> [--now]` prints OPEN and the list file on a second line when the PR is in its repo's open list
# (pr_listed_open; hold.rs dates its cache entry by that file, as old as the list), else the state so_pr_view reads (a
# Forgejo-canonical repo from Forgejo's API, else gh), empty when it cannot say. --now skips the list, which is as old as its
# TTL: a proof of a merge (hold.rs pr_state_now) reads the PR itself (ar-10270). `rbw-listing`: rbw_listing. For the native set's PR
# checks (src/queue/setlink.rs): `pr-dir <ref> [<project>]`, so_pr_dir, and `pr-view <ref> <checkout> <field>`, so_pr_view of one
# field with its exit (3: no such PR). `hand-session [<session>]`: the session, window and host a --running add records, tab
# separated: with no session, this process's own (hand_start, hand_host); the session qualified with its world (qualified).
# `plan-phases <plan>`: plan_phase_list, the checklist's one reader, for the phases-resolve op (src/queue/phaseresolve.rs).
# `class-cfg [--mix]`: class_cfg, the class mix config (empty when the mix is off or its settings cannot be read), for the
# native list, next and place (src/queue/lists.rs) and, with --mix, mix (src/queue/tallies.rs). For the native move,
# requeue and handoff (src/queue/moveverbs.rs, handverbs.rs): `cancel-guard <file> [<ask>]`, cancel_guard on an item the caller holds the
# queue lock for (refused as it dies), and `handoff-head <dir>`, handoff_head.
cmd_glue() {
  # gate: none
  local dir list session='' window='' host=''
  case "${1-}" in
    pr-state) [ $# -eq 2 ] || [ "$#:${3-}" = 3:--now ] || die "usage: agent-queue glue pr-state <ref> [--now]"
      dir="$(so_pr_dir "$2")"
      if [ -z "${3-}" ] && list="$(pr_listed_open "$2" "$dir")"; then printf 'OPEN\n%s\n' "$list"
      else so_pr_view "$2" "$dir" state .state; fi ;;
    rbw-listing) [ $# -eq 1 ] && rbw_listing ;;
    pr-dir) [ $# -eq 2 ] || [ $# -eq 3 ] || die "usage: agent-queue glue pr-dir <ref> [<project>]"
      so_pr_dir "$2" "${3-}" ;;
    pr-view) [ $# -eq 4 ] || die "usage: agent-queue glue pr-view <ref> <checkout> <field>"
      so_pr_view "$2" "$3" "$4" ".$4" 2>/dev/null ;;
    hand-session) [ $# -le 2 ] || die "usage: agent-queue glue hand-session [<session>]"
      if [ $# -eq 2 ]; then session="$2"
      else IFS=$'\t' read -r session window < <(hand_start); host="$(hand_host)"; fi
      session="$(qualified "$session")" || exit 1
      printf '%s\t%s\t%s\n' "$session" "$window" "$host" ;;
    plan-phases) [ $# -eq 2 ] || die "usage: agent-queue glue plan-phases <plan>"
      plan_phase_list "$2" ;;
    class-cfg) [ $# -eq 1 ] || [ "$#:${2-}" = 2:--mix ] || die "usage: agent-queue glue class-cfg [--mix]"
      _settings_ready 2>/dev/null || true
      class_cfg ${2:+"$2"} ;;
    # The caller holds the exclusive lock, so the owner reads under it take none of their own.
    cancel-guard) [ $# -eq 2 ] || [ $# -eq 3 ] || die "usage: agent-queue glue cancel-guard <file> [<ask>]"
      local AQ_HELD=excl
      cancel_guard "$2" "${3-}" ;;
    handoff-head) [ $# -eq 2 ] || die "usage: agent-queue glue handoff-head <dir>"
      handoff_head "$2" ;;
    *) die "usage: agent-queue glue pr-state <ref> [--now] | rbw-listing | pr-dir <ref> [<project>] | pr-view <ref> <checkout> <field> | hand-session [<session>] | plan-phases <plan> | class-cfg [--mix] | cancel-guard <file> [<ask>] | handoff-head <dir>" ;;
  esac
}

# handoff_head <dir> -> the head a handoff carries, `<branch>@<sha>`, or nothing when the trunk already holds it. The work
# must be on origin first: a checkout with uncommitted changes, or a head with work the trunk lacks that origin does not
# have, is refused, so nothing is lost with the old window (agent-queue handoff, src/queue/handverbs.rs).
handoff_head() {
  local dir="$1" br sha trunk remote MERGE_PROOF_REMOTE=origin
  git -C "$dir" rev-parse --git-dir >/dev/null 2>&1 || die "$dir is not a git checkout: pass --dir <the item's worktree>"
  [ -z "$(git -C "$dir" status --porcelain 2>/dev/null)" ] ||
    die "$dir has uncommitted changes: commit and push them first, so the next session starts from them"
  sha="$(git -C "$dir" rev-parse HEAD)"
  proof_remote "$dir" || [ $? = 1 ] || die "$dir: so_forge_remote cannot name the remote it lands on (2: Forgejo-canonical with no remote on a listed host)"
  trunk="$(merge_proof_ref "$dir")" || die "$dir has no $MERGE_PROOF_REMOTE default branch (merge_proof_ref) to tell its work from the trunk's"
  # A head the trunk already holds has no work to carry: the next session starts from the trunk.
  git -C "$dir" merge-base --is-ancestor "$sha" "$trunk" 2>/dev/null && return 0
  br="$(git -C "$dir" symbolic-ref --short -q HEAD)" || die "$dir is on a detached head: put the work on a branch and push it first"
  remote="$(host_creds git -C "$dir" ls-remote "$MERGE_PROOF_REMOTE" "refs/heads/$br" | cut -f1)" || die "$dir cannot read $MERGE_PROOF_REMOTE: its error is above"
  [ "$remote" = "$sha" ] || die "$br at ${sha:0:12} is not on $MERGE_PROOF_REMOTE${remote:+ ($MERGE_PROOF_REMOTE has ${remote:0:12})}: push it first (git push $MERGE_PROOF_REMOTE $br), so the next session starts from it"
  printf '%s@%s\n' "$br" "$sha"
}

# rbw_listing -> "listed" then rbw's folder/name list, or why it could not be read (src/queue/hold.rs rbw_pending). Read-only: only
# `rbw unlocked` and `rbw list --fields folder,name`, never get, unlock or sync (Auth-State Safety). Glue: the evaluator runs it. It reads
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
