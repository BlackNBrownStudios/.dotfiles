# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# fleet-worker-panel.sh - a checkout's git facts where the checkout is. fleet_host_panel (fleet-hosts.sh)
# sends this file's text plus `wp_main` to a fleet worker as `bash -c`, so the worker needs agent-panel,
# agent-core, git and jq, never this file deployed: the script a pass runs there is always the workstation's.
#
# wp_main prints the worker's `agent-panel list --json` rows, each with `git`, its checkout's facts, and
# `wait`, its live processes (wp_wait), and `end`, how its transcript ended (claude_end), in the same ssh call. fleet-sessions turns them into the row's git
# facts (worker_git_facts) and live waits (src/fleet/src/sessions/probes.rs: live_wait, detached_gate, gate_log_idle) and looks its PR up in
# this machine's PR store. Its exit is agent-panel's: 3 is a read with a gap, whose rows still
# print; any other failure prints nothing. A row jq cannot read goes through as it came.
#
# git is {in: "gone"} when the cwd is missing, {in: 0} outside git, else {in: 1, main, origin, branch,
# head, upstream, unpushed, ahead, based, head_at, ahead_paths, dirty}: main is the repo's main checkout (a worker clones each repo at
# the path the workstation has it, so it names the clone there), unpushed the commits on HEAD that no
# remote ref holds, ahead and dirty as `agent-core checkout work` counts them against origin's default
# branch (in a submodule, off both its default branch and the superproject's pin), ahead_paths the
# files ahead, and head_at is HEAD's committer epoch (superseded_here in fleet-sessions reads both).
#
# wp_base needs merge_proof_ref (agent-merge-proof.sh) and name_remote, and wp_git needs main_checkout
# (both origin-repo.sh) defined first: fleet_host_panel sends all three texts.

# wp_base <dir> -> the default branch of the remote that names <dir>'s repo (name_remote), as a ref name
# (merge_proof_ref); nothing when it has none. Thinner than fleet-sessions' default_base, which needs gh
# and this machine's cache: a clone with both an origin and a Forgejo remote reads origin, so a repo
# whose canonical remote is not origin (a Forgejo mirror) can read more files ahead there.
wp_base() {
  MERGE_PROOF_REMOTE="$(name_remote "$1")" merge_proof_ref "$1" && echo
}

# wp_git <dir> <edited files> -> the row's `git` object. `based` says HEAD shares history with the base,
# so an `ahead` of 0 was measured, not a count it could not make (no merge base reads 0). ahead,
# ahead_paths and dirty are `agent-core checkout work` (src/fleet/src/checkout_work.rs), the rule
# fleet-sessions reads in process; a worker whose agent-core cannot answer writes `in: "unread"`, a read
# with a gap, so the pass keeps the row's last cells rather than read it clean.
wp_git() {
  local d="$1" edited="$2" main base up origin sup sbase="" work
  [ -n "$d" ] && [ -d "$d" ] || { echo '{"in":"gone"}'; return; }
  git -C "$d" rev-parse --git-dir >/dev/null 2>&1 || { echo '{"in":0}'; return; }
  # A credential in an https remote stays on the worker: the rows are published (worker-panel.json).
  origin="$(name_url "$d")"
  [[ "$origin" =~ ^([a-z+]+://)[^/@]+@(.*)$ ]] && origin="${BASH_REMATCH[1]}${BASH_REMATCH[2]}"
  main="$(main_checkout "$d")"
  base="$(wp_base "$d")"
  up="$(git -C "$d" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null)"
  # A submodule's work is landed once its superproject's default branch pins it.
  sup="$(git -C "$d" rev-parse --show-superproject-working-tree 2>/dev/null)"
  [ -z "$sup" ] || sbase="$(wp_base "$sup")"
  work="$(printf '%s\n' "$edited" | agent-core checkout work "$d" "$base" "$sbase")" || { echo '{"in":"unread"}'; return; }
  jq -nc \
    --slurpfile work <(printf '%s\n' "$work") \
    --arg main "$main" \
    --arg origin "$origin" \
    --arg branch "$(git -C "$d" rev-parse --abbrev-ref HEAD 2>/dev/null)" \
    --arg head "$(git -C "$d" rev-parse -q --verify HEAD 2>/dev/null)" \
    --arg up "${up#*/}" \
    --arg unpushed "$(git -C "$d" rev-list --count HEAD --not --remotes 2>/dev/null)" \
    --arg based "$(git -C "$d" merge-base HEAD "$base" >/dev/null 2>&1 && echo 1)" \
    --arg hat "$(git -C "$d" log -1 --format=%ct HEAD 2>/dev/null)" \
    '{in: 1, $main, $origin, $branch, $head, upstream: $up, unpushed: ($unpushed | tonumber? // 0),
      ahead: $work[0].ahead, based: ($based == "1"), head_at: ($hat | tonumber? // null),
      ahead_paths: $work[0].ahead_paths, dirty: $work[0].dirty}' 2>/dev/null || echo '{"in":"unread"}'
}

# Files under a session's worktree a running gate writes to: a write within the transcript's idle minutes is
# activity (probes.rs gate_log_idle, ar-42). Here so a worker reads the same list (wp_wait).
: "${FLEET_GATE_LOGS:=Logs/gate.txt Logs/gate-and-land.out}"

# proc_snapshot <prefix>: every process's "pid<TAB>ppid" in <prefix>.ppid and "pid<TAB>cwd" in <prefix>.cwd, each
# moved into place whole and .cwd last, so a reader that sees .cwd (wp_procs, in another row shard) sees both. Its twin on
# this machine is probes.rs Snap, which reads and writes the same files: a change here changes both.
proc_snapshot() {
  local t="$1.$BASHPID"   # expanded here: a pipeline's redirection expands in its own process
  ps -e -o pid=,ppid= 2>/dev/null | awk '{ print $1 "\t" $2 }' > "$t.ppid"
  mv -f "$t.ppid" "$1.ppid"
  ls -l /proc/[0-9]*/cwd 2>/dev/null | sed -nE 's|^.* /proc/([0-9]+)/cwd -> (.*)$|\1\t\2|p' > "$t.cwd" || :   # ls fails on a process that exits mid-read, whatever it listed
  mv -f "$t.cwd" "$1.cwd"
}

# wp_procs <snapshot prefix|""> <cwd> [<claude pid>] -> "pid<TAB>command line" of each process running in <cwd> or
# below it, or below the claude whatever its cwd, less this shell's ancestors and a process with no argv. The
# snapshot is proc_snapshot's, taken on first use; with no prefix the call takes and drops its own. A worker sends
# these lines in its row's `wait` (wp_wait); fleet-sessions reads local rows with its twin, probes.rs procs_of.
wp_procs() {
  local snap="$1" cwd root="${3:-0}" own="" kind pid cmd pick
  cwd="$(realpath "$2" 2>/dev/null)" || return 0
  [[ "$root" =~ ^[0-9]+$ ]] && [ "$root" -gt 1 ] || root=0
  [ -n "$snap" ] || { own="$(mktemp)" || return 0; snap="$own"; }
  [ -f "$snap.cwd" ] || proc_snapshot "$snap"
  local -A skip=()
  # The ancestors (skip), then each process running in <cwd> or below it, or below the claude.
  # The cwd goes in by ENVIRON, not -v, which would read a backslash in it as an escape. FILENAME, not NR == FNR,
  # splits the two files: an empty ppid file (ps failed) must not swallow the cwd lines.
  pick="$({ awk -F'\t' -v me="$$" '{ up[$1] = $2 } END { for (p = me; p > 1; p = up[p]) { print "S\t" p; if (!(p in up)) break } }' "$snap.ppid"
    LW_CWD="$cwd" awk -F'\t' -v r="$root" '
      BEGIN { c = ENVIRON["LW_CWD"] }
      FILENAME == ARGV[1] { up[$1] = $2; next }
      { p = $1
        if (r > 1) { x = up[p]; n = 0; while (x > 1 && x != r && (x in up) && n++ < 64) x = up[x]; if (x == r) { print "P\t" p; next } }
        if ($2 == c || index($2, c "/") == 1) print "P\t" p }' "$snap.ppid" "$snap.cwd"
  } )"
  [ -z "$own" ] || rm -f "$own" "$own".*
  while IFS=$'\t' read -r kind pid; do [ "$kind" != S ] || skip[$pid]=1; done <<<"$pick"
  while IFS=$'\t' read -r kind pid; do
    [ "$kind" = P ] && [ -z "${skip[$pid]:-}" ] || continue
    cmd="$(tr '\0\n\t' '   ' 2>/dev/null < "/proc/$pid/cmdline")"   # one record a process, whatever its argv holds
    [ -z "$cmd" ] || printf '%s\t%s\n' "$pid" "$cmd"
  done <<<"$pick"
}

# checkout_alone <cwd> <target> <rows: agent-panel lines> -> exit 0 when <cwd> is in a git checkout other than $HOME that no
# other row (by its target) has its cwd in, above or below. A gate detached from its claude is tied to a session only by
# its cwd, so a checkout another live row shares, or $HOME, which holds every worktree, names nobody's gate (detached_gate).
# Twin: probes.rs checkout_alone, for local rows.
checkout_alone() {
  local top
  [ -n "$1" ] || return 1   # git -C "" reads the current directory
  top="$(git -C "$1" rev-parse --show-toplevel 2>/dev/null)" && [ "$top" != "$HOME" ] || return 1
  # -R and fromjson?: a line that is not a row is skipped, so it cannot fail the read and make every row alone.
  ! jq -eR --arg t "$2" --arg top "$top" 'fromjson? | objects | select(.target != $t and ((.cwd // "") as $c
    | $c == $top or ($c | startswith($top + "/")) or ($top | startswith($c + "/"))))' <<<"$3" >/dev/null 2>&1
}

# gate_log_min <root> [<file>...] -> the minutes since the newest write to a FLEET_GATE_LOGS file under <root> or to
# a <file>, or nothing when none exists (a write stamped in the future counts as none). Twin: probes.rs gate_log_min.
gate_log_min() {
  local root="$1" f m age now min=""; shift
  local -a logs=()
  read -ra logs <<<"$FLEET_GATE_LOGS"
  logs=("${logs[@]/#/$root/}" "$@")
  now="$(date +%s)"
  for f in "${logs[@]}"; do
    m="$(stat -c %Y "$f" 2>/dev/null)" || continue
    age=$(( (now - m) / 60 ))
    [ "$age" -ge 0 ] && { [ -z "$min" ] || [ "$age" -lt "$min" ]; } && min="$age"
  done
  [ -z "$min" ] || echo "$min"
}

# wp_wait <cwd> <claude pid> <target> <rows: agent-panel lines> <snapshot prefix> -> the row's `wait`, the process facts
# fleet-sessions reads on this machine from /proc, read where the session runs: {procs: [[pid, seconds running,
# command line], ...] (wp_procs, each line cut at 500 characters), alone (checkout_alone), log_min (gate_log_min, or
# null)}. A worker row's gate was never seen without them: 2026-11-29 razer unity-core-playground-agent-10 read STALLED
# 1.7h while its gate-and-land.sh ran (ar-7461).
wp_wait() {
  local cwd="$1" root="" alone=false lines="" pids
  if [ -n "$cwd" ] && [ -d "$cwd" ]; then
    if checkout_alone "$cwd" "$3" "$4"; then alone=true; fi
    root="$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null)" || root="$cwd"
    lines="$(wp_procs "$5" "$cwd" "$2")"
  fi
  pids="$(cut -f1 <<<"$lines" | paste -sd, -)"
  # "pid<TAB>age<TAB>cmd": one ps for the ages; a process gone since the snapshot drops out.
  [ -z "$pids" ] || lines="$(awk -F'\t' 'FILENAME == ARGV[1] { split($0, a, " "); age[a[1]] = a[2]; next }
      ($1 in age) { print $1 "\t" age[$1] "\t" substr($2, 1, 500) }' <(ps -o pid=,etimes= -p "$pids" 2>/dev/null) - <<<"$lines")"
  # bounded: a number, flag or timestamp
  jq -Rsc --argjson alone "$alone" --arg log "$([ -z "$root" ] || gate_log_min "$root")" '
    {procs: (split("\n") | map(select(. != "") | split("\t") | [(.[0] | tonumber), (.[1] | tonumber), (.[2:] | join("\t"))])),
     alone: $alone, log_min: ($log | tonumber? // null)}' <<<"$lines"
}

# The rows are built in WP_ROW_SHARDS shards at once, in the panel's order: one at a time, the workstation's 71 rows took
# 22.8 s of a razer pass, and every remote row waits on this read before a shard there builds it, so razer's ticks ran
# past fleet-state.service's 120 s timeout (2026-12-08, ar-8353).
: "${WP_ROW_SHARDS:=4}"   # mechanism: how a pass fits its unit's timeout, not a policy; 1 is the serial loop
# wp_main -> this machine's agent-panel rows, each with its `git` (wp_git) and `wait` (wp_wait); agent-panel's exit.
wp_main() {
  local out rc=0 snap dir k pids=()
  out="$(agent-panel list --json)" || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || return "$rc"
  # One /proc read for every row's wait.
  snap="$(mktemp)" && proc_snapshot "$snap" || snap=""
  if [[ "$WP_ROW_SHARDS" =~ ^[1-9][0-9]*$ ]] && [ "$WP_ROW_SHARDS" -gt 1 ] && dir="$(mktemp -d)"; then
    for (( k = 0; k < WP_ROW_SHARDS; k++ )); do wp_rows "$dir" "$out" "$snap" & pids+=("$!"); done
    wait "${pids[@]}"   # the shards only: a caller's own jobs are not this read's
    cat "$dir"/[0-9]* 2>/dev/null   # zero-padded names: the glob's order is the panel's
    rm -rf "$dir"
  else
    wp_rows - "$out" "$snap"
  fi
  [ -z "$snap" ] || rm -f "$snap" "$snap".*
  return "$rc"
}

# wp_rows <dir|-> <agent-panel lines> <snapshot prefix> -> each row with its `git` and `wait` (wp_row), on stdout for -.
# As one of wp_main's shards, it claims the next row no shard has by mkdir <dir>/.<n> (atomic on any worker, where flock
# may be missing) and moves it whole to <dir>/<n, zero-padded>, so a shard that dies mid-row leaves no half row for the join.
wp_rows() {
  local i=0 row name
  while IFS= read -r row; do
    i=$((i + 1))
    [ -n "$row" ] || continue
    if [ "$1" = - ]; then wp_row "$row" "$2" "$3"; continue; fi
    mkdir "$1/.$i" 2>/dev/null || continue
    printf -v name '%s/%08d' "$1" "$i"
    wp_row "$row" "$2" "$3" > "$1/.$i/row" && mv -f "$1/.$i/row" "$name"
  done <<<"$2"
}

# wp_row <row> <agent-panel lines> <snapshot prefix> -> the row with its `git` (wp_git), `wait` (wp_wait) and `end` (claude_end's line, only when the transcript ended on one).
wp_row() {
  local row="$1" f g w e=""
  # One jq: the cwd, the claude pid, the target, the transcript, then each edited file on its own line. A row it cannot read reads as
  # gone, and the merge below passes it through as it came.
  mapfile -t f < <(jq -r '.cwd // "", (.pid // 0 | tostring), .target // "", .transcript // "", (.edited_files // [])[]' <<<"$row" 2>/dev/null)
  g="$(wp_git "${f[0]:-}" "$(printf '%s\n' "${f[@]:4}")")"
  w="$(wp_wait "${f[0]:-}" "${f[1]:-0}" "${f[2]:-}" "$2" "$3")" || w=null
  # `end`: how the transcript ended (claude_end, sent with this file), for the one fact only the worker can read: the transcript is there.
  if declare -F claude_end >/dev/null; then e="$(claude_end "${f[3]:-}")" || e=""; fi
  jq -c --slurpfile g <(printf '%s\n' "$g") --slurpfile w <(printf '%s\n' "${w:-null}") --arg e "$e" \
    '. + {git: $g[0], wait: $w[0]} + (if $e != "" then {end: $e} else {} end)' <<<"$row" 2>/dev/null || printf '%s\n' "$row"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
