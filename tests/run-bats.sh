#!/usr/bin/env bash
# run-bats.sh <bats args...>: run the vendored bats with a run dir this script owns, and remove
# it however the run ends. The Makefile's unit, integ and files targets run bats through it.
#
# Why: bats removes its run dir (BATS_RUN_TMPDIR) only in its own EXIT trap, so a run killed past
# that trap (a KILL, or a TERM that reaches the bats main but not GNU parallel's jobs, which each
# set their own process group) left the dir and its tests running (ar-1819). setsid puts bats and
# every job parallel starts in one session, so the reap below reaches them all, along with any
# background process a test left behind. Two paths reap that session: this script's EXIT trap,
# and, for a KILL that skips every trap, the session leader's parent-death TERM (--lead below).
# It also sets the run's soft core limit to 0, caps the size of each file the run writes (--lead below)
# and puts this checkout's agent-core first on PATH (below).
# In CI it also says how full the run left /tmp and fails one past the limit (tmp_room below), and a run
# still going at SHARD_TREE_AT prints its process tree (print_tree below).
set -uo pipefail
# A run writes no core dump unless a test raises the limit itself: a test that crashes a process
# on purpose (jq under a ulimit -v cap) filled the host's coredump store and paged
# NodeCoreDumpStorm on razer-laptop (ar-9326). bats reports the crash; nobody reads the core. Soft
# only, so a nested run in tests/integ/run_bats.bats can raise it and check this line.
ulimit -S -c 0

self=$(readlink -f "$0")
bats="$(dirname "$self")/vendor/bats-core/bin/bats"

# kill_session <pkill match args...>: KILL every live process the args match, and scan again until
# a scan finds none (at most ten passes), then wait for them all to exit. One pkill misses a
# process forked between its scan and its kill, and the pidwait after it then waits on that orphan
# forever: five bats-exec-files held the machine's bats slot 2h on 2026-11-18 (ar-3376). -r leaves
# zombies out, since only their parent's reap clears them.
kill_session() {
  local n=0
  while pkill -KILL -r D,R,S,T,t "$@" 2>/dev/null && ((++n < 10)); do :; done
  pidwait "$@" 2>/dev/null
}

# tmp_room: the CI run's /tmp check. It says how full the filesystem of the run dir is, and on a
# tmpfs at or past TMP_ROOM_MAX_PCT it names the test files whose dirs hold the most and fails.
# Why: a shard's /tmp is 1 GB of memory (tests/docker.sh, the pool job pod's template) and bats keeps
# every test's dir until the run ends, so full sandboxes end a shard with GNU parallel's "Is the disk
# full?" under tests that all read ok, naming no file (ar-10940). For the same reason one read at the
# end is the run's high-water mark, with nothing polled: the run is started --no-tempdir-cleanup, so
# the dirs are still there when this looks, and the reap removes them right after. A file a test
# removed itself before the end is not seen; if that filled /tmp, its own test fails on ENOSPC.
# The five largest of du's "<KB>\t<name>" lines, and the five largest entries of a dir for it to name,
# leaving out one that is a mount of its own (the image's /tmp/testhome): it takes none of this room.
top5() { sort -rn | awk -F'\t' 'NR <= 5 { printf "  %d MB  %s\n", $1 / 1024, $2 }' >&2; }
top_entries() {
  local e; local -a look=()
  for e in "$1"/* "$1"/.[!.]*; do
    if [ -e "$e" ] && ! mountpoint -q "$e"; then look+=("$e"); fi
  done
  [ "${#look[@]}" = 0 ] || du -skx "${look[@]}" 2>/dev/null | top5
}
# measured: 62 shard reads of run 50992137521 (2026-12-21), each of a 1024 MB tmpfs: p50 111 MB,
# p99 and max 354 MB (34%, integ 1/6). The 80% limit is 819 MB.
tmp_room() {
  local max=${TMP_ROOM_MAX_PCT:-80} type total used mount pct run link n dir
  read -r type total used mount < <(df -PkT "$own" | awk 'NR == 2 { print $2, $3, $4, $7 }')
  [ "${total:-0}" -gt 0 ] || { echo "run-bats.sh: df reads no size for $own, so its room is unknown" >&2; return 0; }
  pct=$((used * 100 / total))
  echo "run-bats.sh: $mount ($type) holds $((used / 1024)) of $((total / 1024)) MB (${pct}%) at the end of the run" >&2
  # A disk is shared with whatever else the host holds, so only a memory /tmp is this run's to answer for.
  [ "$type" = tmpfs ] && [ "$pct" -ge "$max" ] || return 0
  echo "run-bats.sh: FAIL: that is at or past the ${max}% limit. The test files whose dirs hold the most:" >&2
  for run in "$own"/bats-run-*; do
    # test/<n> is the dir of the test on line n of bats' test list, file/<k> the dir of file k, which
    # its "<k>-<name>.source_file" link names. The masters a run hard links into those dirs (front-*) go
    # first, as du counts a file once, under the first name it meets; suite/ is the suite's shared HOME.
    {
      for link in "$run"/file/*.source_file; do
        [ -L "$link" ] || continue
        n=${link##*/}
        printf 'file\t%s\t%s\n' "${n%%-*}" "$(readlink "$link")"
      done
      du -sk "$run"/front-* "$run"/test/*/ "$run"/file/*/ "$run"/suite 2>/dev/null
    } | awk -F'\t' -v list="$run/test_list_file.txt" '
      BEGIN { while ((getline line < list) > 0) { split(line, f, "\t"); test[++t] = f[1] } }
      $1 == "file" { src[$2] = $3; next }
      { path = $2; sub(/\/$/, "", path); n = split(path, part, "/")
        who = part[n - 1] == "test" ? test[part[n]] : part[n - 1] == "file" ? src[part[n]] : part[n]
        kb[who == "" ? path : who] += $1 }
      END { for (w in kb) printf "%d\t%s\n", kb[w], w }' | top5
  done
  # A bare mktemp lands in the run's TMPDIR, and another process's write anywhere on the mount.
  for dir in "$own" "$mount"; do
    echo "run-bats.sh: and $dir by top-level entry, for a write outside the test dirs:" >&2
    top_entries "$dir"
  done
  return 1
}

# print_tree: every process of this pid namespace (in CI the shard's own container) as a tree with what each
# waits in, then each one's open pipes, so the log of a shard cut in a hang names the test and the process it
# waits on, and who holds the other end. bats --jobs prints nothing of a file until every file before it has
# ended, so without this a cut shard's log named no more than the first unfinished file (ar-11461).
print_tree() {
  echo "run-bats.sh: still running at SHARD_TREE_AT, the shard's process tree:"
  ps -ww -e -o pid,ppid,sid,etimes,stat,wchan:20,args --forest | cut -c1-400
  echo "run-bats.sh: the pipes each process holds, as fd=pipe:"
  find /proc/[0-9]*/fd -maxdepth 1 -lname 'pipe:*' -printf '%h %f=%l\n' 2>/dev/null |
    awk '{ split($1, p, "/"); if (!(p[3] in held)) pid[++n] = p[3]; held[p[3]] = held[p[3]] " " $2 }
      END { for (i = 1; i <= n; i++) print "  " pid[i] ":" held[pid[i]] }'
}

# --lead <wrapper pid> <bats args...>: the session leader, a child of the wrapper started with a
# parent-death TERM, with TMPDIR the owned dir. A wrapper killed past its traps (a KILL from the
# tool or hook that ran it) reaps nothing, and the session it started ran on for hours: a parallel
# job's bats-exec-file waits forever for a semaphore slot once the bats main has removed its run
# dir (ar-3253). The kernel TERMs this leader when the wrapper dies, however it dies, and the
# leader then kills the rest of its session (-A spares itself) and removes the owned dir, as the
# wrapper's reap would. It removes only a bats-run-* dir, so a hand run cannot delete a real TMPDIR.
if [ "${1:-}" = --lead ]; then
  case "${TMPDIR:-}" in */bats-run-*) ;; *) echo "run-bats.sh: --lead is internal" >&2; exit 2 ;; esac
  lead_reap() { kill_session -A -s $$; rm -rf -- "$TMPDIR"; exit 143; }
  trap lead_reap TERM HUP
  [ "$PPID" = "$2" ] || lead_reap   # the wrapper died before the parent-death signal was set
  shift 2
  trap '' INT                       # the wrapper's Ctrl-C is for bats, which reports it
  # Each file the run writes is capped at 64 MiB (ulimit counts 1024-byte blocks), unless the caller
  # set a tighter limit: a debugging `set -x` in a test fed bats' own output until its 1.out held
  # 4.6 GB of a 5 GB /tmp, and other sessions lost their command output (ar-11286, ar-11393).
  # measured: the largest file a sandbox copies is the unoptimized fleet-bench CI builds, 39 MiB (2026-12-23).
  # Soft only, so a test that needs more raises it, and set here so the wrapper's own ledger append is
  # not capped. XFSZ goes back to its default for bats: under a caller that ignored it (Python does) a
  # runaway test would spin on EFBIG instead of dying.
  fsize_cap=65536
  cur_fsize=$(ulimit -S -f)
  if [ "$cur_fsize" = unlimited ] || [ "$cur_fsize" -gt "$fsize_cap" ]; then
    ulimit -S -f "$fsize_cap"
  fi
  env --default-signal=INT,XFSZ "$bats" "$@" <&0 &
  wait $!
  exit
fi

# Every run outside CI is recorded where the hub's Jobs list reads it (source `tests`, hub-core
# jobs/local.rs): a live file `$LOCAL_TESTS_LIVE/<pid>` while it runs, and one ledger row when it
# ends, `end start result kind worktree branch repo waited what`, tab-separated (the Unity ledger's
# columns, then a waited column the reader keeps, always 0 here, and the test files).
# Why: the runs were invisible, so nine stacked suites showed only as a load number
# (ar-3291). A nested run (a test of this script) inherits RUN_BATS_OUTER and records nothing, and
# neither does CI.
own= sid= nap= rec= trace_dir=
ledger="${LOCAL_TESTS_LEDGER:-${XDG_STATE_HOME:-$HOME/.local/state}/local-tests/runs.tsv}"
live="${LOCAL_TESTS_LIVE:-${XDG_RUNTIME_DIR:-/tmp}/local-tests}"
record_live() {   # this run's live line, replaced whole so a reader never sees half of it
  printf '%s\trunning\tbats\t%s\t%s\t%s\t%s\n' "$t_run" "$wt" "$branch" "$repo" "$what" \
    >"$live/.$$" 2>/dev/null && mv -f -- "$live/.$$" "$live/$$"
}
is_run() {        # <pid>: alive and still a run of this script, not a pid reused since a KILL
  kill -0 "$1" 2>/dev/null && { [ ! -r "/proc/$1/cmdline" ] || grep -qa run-bats "/proc/$1/cmdline"; }
}
record_end() {    # <exit status>
  local end res
  printf -v end '%(%s)T' -1
  case "$1" in 0) res=pass ;; 1) res=fail ;; 129|130|143) res=killed ;; *) res=error ;; esac
  rm -f -- "$live/$$"
  mkdir -p "${ledger%/*}" 2>/dev/null &&
    printf '%s\t%s\t%s\tbats\t%s\t%s\t%s\t0\t%s\n' "$end" "$t_run" "$res" "$wt" "$branch" "$repo" \
      "$what" >>"$ledger"
}
if [ -z "${RUN_BATS_OUTER:-}" ] && [ -z "${CI:-}" ]; then
  export RUN_BATS_OUTER=$$
  rec=1
  top=$(dirname "$(dirname "$self")")   # the checkout this script is in, whatever the cwd
  top=$(git -C "$top" rev-parse --show-toplevel 2>/dev/null || echo "$top")
  common=$(git -C "$top" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
  wt=${top##*/} branch=$(git -C "$top" branch --show-current 2>/dev/null) repo=${common%/.git}
  repo=${repo##*/} repo=${repo#.} what=
  for a in "$@"; do   # the test files, or the dirs (make test-unit passes tests/unit)
    case "$a" in *.bats) ;; *) [ -d "$a" ] || continue ;; esac
    a=${a%/} what+="${what:+ }${a##*/}"
  done
  what=${what:0:120}
  printf -v t_run '%(%s)T' -1
  mkdir -p "$live" 2>/dev/null
  for f in "$live"/*; do [ -e "$f" ] && ! is_run "${f##*/}" && rm -f -- "$f"; done  # dead runs
  record_live
  trap 'rm -f -- "$live/$$"' EXIT
fi
# Made just before the reap is armed: a signal before here leaves no dir, and the next run's sweep
# of dead runs takes a live file it left.
own=$(mktemp -d "${TMPDIR:-/tmp}/bats-run-XXXXXX") || exit 1

# pidwait returns once every process it matched has exited (it waits on pidfds), so nothing of the
# session still writes into the dir when rm runs.
reap() {
  local rc=$? full=
  [ -z "$nap" ] || kill "$nap" 2>/dev/null
  if [ -n "$sid" ]; then
    kill_session -s "$sid"
  fi
  # Not on a HUP or TERM (129, 143): those reap at once. A green run that left /tmp past the limit is red.
  if [ -n "${CI:-}" ] && [ -n "$sid" ] && [ "$rc" != 129 ] && [ "$rc" != 143 ]; then
    tmp_room || { full=1; [ "$rc" != 0 ] || rc=1; }
  fi
  rm -rf -- "$own"
  if [ -n "$trace_dir" ]; then
    for f in "$trace_dir"/*; do [ ! -s "$f" ] || sort -u -o "$f" "$f"; done
  fi
  [ -n "$rec" ] && record_end "$rc"
  [ -z "$full" ] || exit "$rc"   # an EXIT trap keeps the run's status unless it exits with another
}
# A Ctrl-C reaches the terminal's process group, this script, and not bats in its own session:
# hand it on so bats stops and prints its summary as it would by hand, then reap. A second Ctrl-C
# reaps at once. HUP and TERM (the stop hook's timeout) reap at once: no KILL follows them.
interrupt() {
  trap 'exit 130' INT
  [ -n "$sid" ] && kill -INT -- "-$sid" 2>/dev/null && wait "$sid"
  exit 130
}
trap reap EXIT
trap 'exit 129' HUP
trap interrupt INT
trap 'exit 143' TERM

# FN_TRACE=1 (tests.yml's fast shards on a full run) records the repo functions each test file
# reaches: every bash process the run starts sources tests/helpers/fn-trace/hook.bash, which writes
# them under tests/artifacts/fn-trace/, and tests/fn-trace.sh builds the picker's map from those.
# The hook's own frames stay out of bats' failure traces (BATS_DEBUG_EXCLUDE_PATHS, one path). Each
# process appends what it called, so the run that set the trace up sorts each file to its unique lines
# as it ends (reap): a two-test file wrote 95 KB, mostly repeats. A run inside a traced test keeps
# the outer run's trace.
if [ -n "${FN_TRACE:-}" ] && [ -z "${PICK_TRACE_DIR:-}" ]; then
  trace_root=$(cd "$(dirname "$self")/.." && pwd -P)
  trace_dir=$trace_root/tests/artifacts/fn-trace
  export PICK_TRACE_ROOT=$trace_root PICK_TRACE_DIR=$trace_dir
  export BASH_ENV=$trace_root/tests/helpers/fn-trace/hook.bash BATS_DEBUG_EXCLUDE_PATHS=$trace_root/tests/helpers/fn-trace
  mkdir -p "$trace_dir" || exit 1
fi

# The bash a test runs calls `agent-core settings` from PATH (P187), as the deployed tools do, so
# the run puts this checkout's agent-core (its .local/bin link into target/release) first on PATH,
# alone: the fast tier's PATH has none, and a host's PATH has the deployed main build, not the
# build of the change under test. A suite's own stub dir, prepended in its setup, still wins.
core=$(dirname "$(dirname "$self")")/.local/bin/agent-core
if [ -x "$core" ]; then
  mkdir "$own/.path" && ln -s "$core" "$own/.path/agent-core" && export PATH="$own/.path:$PATH"
fi

# bats resets BATS_RUN_TMPDIR from the environment and makes its run dir under TMPDIR, so TMPDIR
# is the owned dir: the run dir, parallel's buffer files and a test's bare mktemp all land in it.
# A background job of a non-interactive shell is not a process group leader, so setsid does not
# fork and $! is the new session's id, the leader's pid, whose parent is this script. Such a job
# also starts with stdin on /dev/null and SIGINT ignored, past any trap: <&0 keeps stdin, and the
# leader's env restores SIGINT for bats so the Ctrl-C handed on reaches it.
# The tree time is this run's own: a run nested in a test must not print one too.
tree_at=${SHARD_TREE_AT:-}
unset SHARD_TREE_AT
TMPDIR="$own" setsid setpriv --pdeathsig TERM "$self" --lead $$ ${CI:+--no-tempdir-cleanup} "$@" <&0 &
sid=$!
# SHARD_TREE_AT (epoch seconds, tests.yml's fast shards) is just before the shard is cut: a run still going
# then prints its tree, once, and goes on to its end or the cut. The nap is that one deadline, not a poll:
# wait -n returns at whichever ends first.
if [ -n "$tree_at" ]; then
  left=$((tree_at - $(date +%s)))
  setpriv --pdeathsig TERM sleep "$((left > 0 ? left : 0))" </dev/null >/dev/null 2>&1 &
  nap=$!
  ended='' rc=0
  wait -n -p ended "$sid" "$nap" || rc=$?
  [ "$ended" = "$nap" ] || exit "$rc"
  nap=''
  print_tree >&2
fi
wait "$sid"
