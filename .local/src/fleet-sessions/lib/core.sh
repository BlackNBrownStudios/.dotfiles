# shellcheck shell=bash
# fleet-sessions lib/core.sh: Shared forge and git helpers (repo_slug, canonical_remote, forge_of, default_base, fetch_once, unreadable, blind_row), the lease checks holds and lease_held, and main (the subcommand dispatch).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# repo_slug <dir> -> the origin URL as a file-name-safe key (cache files, NIGHTLY ledger ids).
repo_slug() {
  local LC_ALL=C url f="${CACHE:+$CACHE/slug_${1//\//%}}"   # C: one _ per byte, as tr -c gave
  # One answer per directory per pass: 736 calls of git and tr were a tenth of a pass's forks (2026-11-16).
  if [ -n "$f" ] && [ -s "$f" ]; then IFS= read -r url < "$f"; printf '%s' "$url"; return; fi
  url="$(git -C "$1" remote get-url origin 2>/dev/null)" || return 1
  url="${url//[!A-Za-z0-9]/_}"
  [ -z "$f" ] || { printf '%s\n' "$url" > "$f.$BASHPID" && mv -f "$f.$BASHPID" "$f"; }
  printf '%s' "$url"
}

# unreadable <name>: this pass could not read <name>, so the state document names it.
unreadable() { echo "$1" >> "$CACHE/unreadable"; }

# blind_row: the row collect is building read a source that failed, on this call or earlier in the
# pass, so tick keeps that row's last cells (keep_blind). Every read of a failed source calls it.
# Its mark is the row's shard's (collect_shard sets ROW_SHARD), as each shard builds its own row.
blind_row() { : > "$CACHE/blind_row${ROW_SHARD:-}"; }

# pass_fill <file> <command...>: fill a pass cache with <command>'s stdout, or nothing when it fails, unless <file> exists,
# under a lock (.<file>.lock: no glob of the cache reads it) and checked again under it, so of the row shards that miss
# it at once (collect_shards) one fills it and the rest wait and read it. The output lands by mv, so a reader that sees
# <file> sees the whole fill and any side file <command> wrote. fd 9 is closed for <command>, so a process it leaves
# running (an ssh ControlPersist master) does not hold the lock. Nested fills of other files stack.
pass_fill() {
  local f=$1 t; shift
  [ -e "$f" ] && return 0
  t="$f.$BASHPID"   # expanded here: an external command's redirection expands in its own process
  { flock 9; [ -e "$f" ] || { "$@" > "$t" 9>&- || : > "$t"; mv -f "$t" "$f"; }; } 9>"${f%/*}/.${f##*/}.lock"
}

# canonical_remote <dir> -> the git remote a checkout's default branch lives on: the Forgejo remote of a
# Forgejo-canonical repo (home-config: `forgejo`; its `origin` is the GitHub mirror, which trails a merge until
# the mirror runs), else origin. so_forge_remote is the rule agent-land shares.
canonical_remote() { local r; r="$(forge_of "$1")" || return; printf '%s\n' "${r%% *}"; }

# forge_of <dir> -> so_forge_remote's "<remote> HOST/OWNER/REPO" for a checkout that lands on Forgejo, else
# "origin". One answer per directory per pass, for canonical_remote. A forge that cannot be read (an
# unbuilt fleet-forge) fails it, uncached, never reads as origin.
forge_of() {
  local r rc=0 f="${CACHE:+$CACHE/canon_${1//\//%}}"
  if [ -n "$f" ] && [ -s "$f" ]; then cat "$f"; return; fi
  r="$(so_forge_remote "$1")" || rc=$?
  case $rc in 0) ;; 1 | 2) r=origin ;; *) return "$rc" ;; esac
  [ -z "$f" ] || { printf '%s\n' "$r" > "$f.$BASHPID" && mv -f "$f.$BASHPID" "$f"; }
  printf '%s\n' "$r"
}

# default_base <dir> -> <canonical remote>/<default branch>, kept in MAIN_CACHE for FLEET_BASE_TTL across passes.
# The cache key names the remote too: clones of one origin URL may not share a forgejo remote.
# GitHub's answer wins: a remote's HEAD is set at clone time and goes stale when the default branch changes.
# The canonical remote's own default (merge_proof_branch: its HEAD symref, which a later `git remote add` never
# sets, else its develop, main or master) is the offline fallback, and a name this clone has no remote ref for is unused.
default_base() {
  local d="$1" key pass slug rem
  slug="$(repo_slug "$d")" || { echo origin/main; return; }
  rem="$(canonical_remote "$d")"
  key="$MAIN_CACHE/base_${slug}_$rem" pass="$CACHE/base_${slug}_$rem"
  if [ -s "$key" ] && [ $(( $(date +%s) - $(date -r "$key" +%s) )) -lt "$FLEET_BASE_TTL" ]; then cat "$key"; return; fi
  pass_fill "$pass" default_base_fill "$d" "$rem" "$key"
  cat "$pass"
}

# default_base_fill <dir> <remote> <key>: default_base's one read a pass, under pass_fill.
default_base_fill() {
  local d="$1" rem="$2" key="$3" b confirmed=
  b="$(cd "$d" && gh repo view --json defaultBranchRef -q .defaultBranchRef.name 2>/dev/null)"
  if [ -n "$b" ] && git -C "$d" rev-parse -q --verify "refs/remotes/$rem/$b" >/dev/null 2>&1; then
    confirmed=1
  else
    b="$(MERGE_PROOF_REMOTE="$rem" merge_proof_branch "$d")"
  fi
  # Only GitHub's answer outlives the pass: the symref may be the stale one, and a refused call must not pin it.
  if [ -n "$confirmed" ]; then mkdir -p "$MAIN_CACHE"; echo "$rem/$b" > "$key.$BASHPID" && mv "$key.$BASHPID" "$key"; fi
  echo "$rem/${b:-main}"
}

# fetch_once <dir>: with FLEET_FETCH=1 (tick sets it), fetch the canonical remote once per repo per pass,
# so behind and conflicts are measured against the remote tip, not the last manual fetch.
# Worktrees of one repo share its refs, so one fetch covers them all.
fetch_once() {
  [ "${FLEET_FETCH:-0}" = 1 ] || return 0
  local key
  key="$CACHE/fetched_$(repo_slug "$1")" || return 0
  pass_fill "$key" fetch_quiet "$1" "$(canonical_remote "$1")"
}

# fetch_quiet <dir> <remote>: fetch_once's fetch, its stderr dropped.
fetch_quiet() { git -C "$1" fetch -q "$2" 2>/dev/null; }

# prof <step> <command...>: run the command; with FLEET_SESSIONS_PROFILE=<file>, append "<step>\t<wall ms>\t<cpu ms>"
# to that file, cpu being this shell's and its reaped children's user plus sys (prof_cpu, so no fork
# measures it). Off, it costs one test. fleet-state.service turns it on, and tick prints the sums (prof_summary).
# Why: the pass cost 66.7 s of CPU a minute (ar-6797) and nothing said which step spent it (ar-7540).
prof() {
  local __pstep=$1 __pw0 __pc0 __pc1 __prc=0
  shift
  [ -n "${FLEET_SESSIONS_PROFILE:-}" ] || { "$@"; return; }
  __pw0=${EPOCHREALTIME//[!0-9]/}
  prof_cpu __pc0
  "$@" || __prc=$?
  prof_cpu __pc1
  printf '%s\t%s\t%s\n' "$__pstep" $(( (${EPOCHREALTIME//[!0-9]/} - __pw0) / 1000 )) $(( __pc1 - __pc0 )) >> "$FLEET_SESSIONS_PROFILE"
  return "$__prc"
}

# prof_cpu <var>: set <var> to this shell's user and sys plus its reaped children's, in ms: utime, stime, cutime
# and cstime of /proc/$BASHPID/stat, read by a builtin, in clock ticks of 10 ms (USER_HZ, 100 on Linux). Never a
# $(...): a forked shell reads that fork's own, near zero. No file and no fork, since every tick profiles each step
# of each row (ar-8456).
prof_cpu() {
  local -n __pms=$1
  local __st
  local -a __f
  __pms=0
  read -r __st < "/proc/$BASHPID/stat" || return 0
  read -ra __f <<<"${__st##*) }"   # fields 3 on; the comm before ") " may hold a space
  __pms=$(( (__f[11] + __f[12] + __f[13] + __f[14]) * 10 ))
}

# prof_summary <profile file> <byte offset> <wall ms> <cpu ms> <verb> -> one line: the tick's wall and CPU time, then each
# step the profile recorded past <offset>, in the order it first ended, as <step> <wall>/<cpu> seconds summed over its
# runs, with xN for a step that ran N times (a per-row step, once per row). tick prints it to the journal.
prof_summary() {
  tail -c +"$(( $2 + 1 ))" "$1" 2>/dev/null | awk -F'\t' -v w="$3" -v c="$4" -v verb="$5" '
    NF == 3 { if (!($1 in n)) o[++k] = $1; n[$1]++; sw[$1] += $2; sc[$1] += $3 }
    END {
      printf "fleet-sessions: tick %s %.1fs wall %.1fs cpu; per step, wall/cpu s:", verb, w / 1000, c / 1000
      for (i = 1; i <= k; i++) { s = o[i]; printf " %s%s %.1f/%.1f", s, (n[s] > 1 ? "x" n[s] : ""), sw[s] / 1000, sc[s] / 1000 }
      print ""
    }'
}

# holds: the sibling fleet-shepherd's lease check, by path, so a test runs this checkout's.
holds() { "$SESSIONS_BIN/fleet-shepherd" holds; }

# lease_held: this machine holds the fleet lease, as it last read it (no network).
lease_held() { "${FLEET_LEASE:-fleet-lease}" held >/dev/null 2>&1; }

# usage: the header comment of the entry script, down to the Buckets paragraph.
usage() { sed -n '2,/^# Buckets:/{/^# Buckets:/!p}' "$0"; }

main() {
  # A verb's --help is the usage, before the verb reads its arguments: `escalate --help` died on
  # an unbound $2 in escalate (ar-9604). stages passes it on to fleet-stages.py, which has its own.
  if [ "${1:-}" != stages ]; then
    case "${2:-}" in -h|--help) usage; return ;; esac
  fi
  case "${1:-}" in
    # A ledger write is the shepherd acting: only the pass holding its lease may (fleet-shepherd holds).
    mark) holds || return; shift; mark "$@"; return ;;
    escalate) holds || return; shift; escalate "$@"; return ;;
    nudged) shift; nudged "${1:?sid}" "${2:?fact}"; return ;;
    label) shift; label "$@"; return ;;
    # The unit's ExecCondition gates the scheduled tick; this gates a hand run. The ledger is the
    # fleet's one copy (shepherd/ in the ~/.agent store) and fleet_sessions.prom a singleton: a hand
    # tick on razer-laptop wrote its rows over the holder's watch.state, logged every fleet-home
    # session gone, and the store merge stuck on it (2026-11-21, ar-3439).
    tick)
      lease_held ||
        { echo "fleet-sessions: tick skipped: this machine does not hold the fleet lease (fleet-lease status)" >&2; return 0; }
      tick; return ;;
    explain) shift; explain "$@"; return ;;
    stages) shift; python3 "$SESSIONS_BIN/../lib/fleet-stages.py" --log "$LEDGER/watch.log" --state "$STATE_FILE" "$@"; return ;;
    close)
      if [ "${2:-}" = --self ]; then
        CLOSE_SELF="$(resolve_sid "${3:-self}")" || return 2
        if on_worker; then close_self_held; return; fi
        close_self_ticked && return 0
      else shift; close_view "$@"; return; fi ;;
    "") list_view; return ;;
    -h|--help) usage; return ;;
  esac
  local rows t0
  [ "${1:-}" != --fresh ] || shift
  t0="$(date +%s)"
  pass; rows="$PASS_ROWS"
  case "${1:-}" in
    --json) [ -n "$rows" ] && json_rows <<<"$rows"; return 0 ;;
    --write) write_state "$t0" "$rows"; return ;;
    close) close_self "$rows"; return ;;
  esac
  local b
  for b in NIGHTLY CHECKOUT SHARED $BUCKET_ORDER; do
    awk -F'\t' -v b="$b" '$1 == b' <<<"$rows" | sort -t$'\t' -k2 | {
      first=1
      while IFS=$'\t' read -r _ target _ _ branch pr idle _ _ n reason _ _ _ dsp _ _ _ _ _ _ _ _ _ _ lbl _; do
        [ "$first" = 1 ] && { echo "$b"; first=0; }
        printf '  %-44s %-28s %-6s %4sm  %s%s%s%s\n' "${target#*/}" "$branch" "$pr" "$idle" "$reason" \
          "$([ "$n" = 1 ] && echo '  (nudged)')" "$([ "${dsp:--}" != - ] && echo "  [dispatch: $dsp]")" \
          "$([ "${lbl:--}" != - ] && echo "  [labels: $lbl]")"
      done
    }
  done
}
