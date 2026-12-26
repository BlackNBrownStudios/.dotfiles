#!/usr/bin/env bash
# pick-replay.sh - replay past main commits through a picker and total the bats seconds each run picks.
#
#   pick-replay.sh run    -o <outdir> [-n <count>] [-g <path ERE>] [-c <commits file>] [-p <picker rev>] [-k <agent-core>] [-j <jobs>]
#   pick-replay.sh report -w <weights table> <outdir> [<outdir of a second picker>]
#
# run: for each of the newest <count> first-parent commits of origin/main (default 30) that touch a path
#      matching <path ERE> (default every commit), or for each commit of <commits file>, checks the commit
#      out in a scratch worktree, lays the picker files of <picker rev> (default HEAD) over it, with <agent-core>
#      (the picker's Rust half, built at <picker rev>; default this checkout's build) as its agent-core, and runs
#      `tests/pick.sh unit <commit>^`, which is what the weights job of a PR does. It writes
#      <outdir>/commits and, per commit, <sha>.picked (one file a line), <sha>.why (the pick's stderr) and, once the pick exited 0, <sha>.done.
#      One pick call takes 1 to 2 minutes, so a replay is <count> / <jobs> of those: run it in the background.
# report: the table of picked files and predicted bats seconds a commit, the median and p90 over all of them
#      and over the ones that touch the fast fleet tools, and, with a second outdir, the files the second picker dropped.
#      Seconds come from the weights table (the `shard-weights` artifact, seconds<TAB><tier>/<basename>); a
#      file it lacks weighs the table's p90, as tests/shard.sh weighs it.
# Why: a picker change is judged by the seconds it takes off a real run, and by the files it stops picking
# (ci.md: a picker that misses a dependency is taught it, the gate is never widened). ar-8506.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$HERE/.." && pwd -P)
# The files that make up the picker: pick.sh sources test-pick.sh, which sources uncomment.sh; crate-links.sh,
# which finds the fronts a crate change rebuilds; and, with a map, tests/pick-trace.sh, which a picker rev older
# than the trace pick lacks. uncomment.sh runs agent-core's `pick` verbs (the judge too, `pick files`), the
# binary run_one lays in beside them (-k).
PICKER_FILES='tests/pick.sh .local/lib/test-pick.sh .local/lib/uncomment.sh .local/lib/crate-links.sh tests/pick-trace.sh'
# The commits report's second set: a change to a fast fleet tool.
FLEET_RE='^\.local/src/(agent-queue|fleet-dispatch)/'

die() { echo "pick-replay: $*" >&2; exit 2; }

# one_workspace <worktree>: a commit before the one workspace (ar-10965) as crate-links.sh reads one after it:
# each front's link into the workspace's target, and a workspace that lists the crates. Why: the picker found
# no front in such a commit, so a replay counted no crate rebuild and read 25 of 30 commits wide where all 30 are (ar-11226).
one_workspace() {
  local wt=$1 l t
  for l in "$wt"/.local/bin/*; do
    t=$(readlink "$l") || continue
    case $t in ../src/*/target/release/*) ln -sfn "../src/target/release/${t##*/}" "$l" ;; esac
  done
  { echo '[workspace]'; echo 'members = ['
    git -C "$wt" ls-files '.local/src/*/Cargo.toml' | sed -nE 's#^\.local/src/([^/]+)/Cargo\.toml$#  "\1",#p'
    echo ']'; } >"$wt/.local/src/Cargo.toml"
}

run_one() { # <worktree> <sha> <picker rev> <outdir> <agent-core>
  local wt=$1 sha=$2 rev=$3 out=$4 core=$5 f made= laid=
  git -C "$wt" checkout -q --detach "$sha"
  # The build the commit's .local/bin/agent-core link names, git-ignored, so the checkouts keep it.
  # Both layouts: a commit before the one workspace (ar-10965) links into the fleet crate's own target.
  for d in fleet/target target; do mkdir -p "$wt/.local/src/$d/release" && ln -sfn "$core" "$wt/.local/src/$d/release/agent-core"; done
  # A commit before the tracked link (a2f5344d23) gets one for this run, gone before the next checkout.
  [ -L "$wt/.local/bin/agent-core" ] || { ln -s ../src/target/release/agent-core "$wt/.local/bin/agent-core" && made=1; }
  for f in $PICKER_FILES; do
    # Only pick-trace.sh may be missing at the rev; a failed read of any other picker file is a broken replay.
    if [ "$f" = tests/pick-trace.sh ] && ! git -C "$REPO" cat-file -e "$rev:$f" 2>/dev/null; then rm -f "$wt/$f"; continue; fi
    git -C "$REPO" show "$rev:$f" >"$wt/$f" || die "cannot read $f at $rev"
  done
  chmod +x "$wt/tests/pick.sh"
  [ -f "$wt/.local/src/Cargo.toml" ] || { one_workspace "$wt" && laid=1; }
  if (cd "$wt" && ./tests/pick.sh unit "$sha^" >"$out/$sha.picked" 2>"$out/$sha.why"); then : >"$out/$sha.done"; else echo "pick-replay: pick failed on $sha" >&2; fi
  git -C "$wt" checkout -q -- .
  [ -z "$laid" ] || rm -f "$wt/.local/src/Cargo.toml"
  [ -z "$made" ] || rm -f "$wt/.local/bin/agent-core"
}

cmd_run() {
  local out='' count=30 grep_re='' commits='' rev=HEAD jobs=4 core=$REPO/.local/bin/agent-core o
  while getopts o:n:g:c:p:k:j: o; do
    case $o in o) out=$OPTARG ;; n) count=$OPTARG ;; g) grep_re=$OPTARG ;; c) commits=$OPTARG ;; p) rev=$OPTARG ;; k) core=$OPTARG ;; j) jobs=$OPTARG ;; *) exit 2 ;; esac
  done
  [ -n "$out" ] || die "run needs -o <outdir>"
  core=$(readlink -f "$core") && "$core" pick uncomment </dev/null >/dev/null 2>&1 ||
    die "the agent-core $core does not run pick uncomment; build the picker rev's: cargo build --release --manifest-path .local/src/fleet/Cargo.toml --bin agent-core"
  mkdir -p "$out" && out=$(cd "$out" && pwd -P)
  if [ -n "$commits" ]; then
    cp "$commits" "$out/commits"
  elif [ -z "$grep_re" ]; then
    git -C "$REPO" rev-list --first-parent -n "$count" origin/main >"$out/commits"
  else
    git -C "$REPO" log --first-parent -n 2000 --format='commit %H' --name-only origin/main |
      RE=$grep_re awk -v max="$count" 'BEGIN {re = ENVIRON["RE"]} /^commit /{c=$2; next} NF && c != "" && $0 ~ re && !(c in s) {s[c]; if (++n <= max) print c}' >"$out/commits"
  fi
  local slot=0 pids=() i=0 sha
  # Flat under ~/.worktrees, named <repo>-<slug>, as every worktree is.
  scratch="$HOME/.worktrees/dotfiles-pick-replay-$$"
  trap 'for w in "$scratch"-*; do git -C "$REPO" worktree remove --force "$w" 2>/dev/null; done' EXIT
  while [ "$slot" -lt "$jobs" ]; do git -C "$REPO" worktree add -q --detach "$scratch-$slot" origin/main; slot=$((slot + 1)); done
  for slot in $(seq 0 $((jobs - 1))); do
    (
      i=0
      while read -r sha; do
        [ $((i % jobs)) -eq "$slot" ] && { [ -e "$out/$sha.done" ] || run_one "$scratch-$slot" "$sha" "$rev" "$out" "$core"; }
        i=$((i + 1))
      done <"$out/commits"
    ) &
    pids+=($!)
  done
  local rc=0
  for i in "${pids[@]}"; do wait "$i" || rc=2; done
  echo "pick-replay: $(wc -l <"$out/commits") commits in $out" >&2
  [ "$rc" -eq 0 ] || die "a replay slot failed (above)"
}

# seconds <weights> <picked file list on stdin>: the predicted seconds, one number. A file the table lacks
# weighs the table's p90 (tests/shard.sh does the same).
seconds() {
  local p90
  p90=$(awk -F'\t' '!/^#/ && $2 ~ /^unit\// { print $1 }' "$1" | sort -g | awk '{ v[NR] = $1 } END { print NR ? v[int((NR * 9 + 9) / 10)] : 1 }')
  awk -F'\t' -v p90="$p90" '
    NR == FNR { if (!/^#/ && NF >= 2) w[$2] = $1; next }
    NF { b = $0; sub(/^.*\//, "", b); k = "unit/" b; s += (k in w) ? w[k] : p90 }
    END { printf "%.0f\n", s }' "$1" -
}

median_p90() { # <numbers on stdin>: median and p90
  sort -g | awk '{ v[NR] = $1 } END { if (!NR) { print "0 0"; exit } printf "%.0f %.0f\n", v[int((NR + 1) / 2)], v[int((NR * 9 + 9) / 10)] }'
}

cmd_report() {
  local w='' o
  while getopts w: o; do case $o in w) w=$OPTARG ;; *) exit 2 ;; esac; done
  shift $((OPTIND - 1))
  [ -r "$w" ] || die "report needs -w <weights table>"
  local a=${1-} b=${2-}
  [ -s "$a/commits" ] || die "report needs the outdir of a run"
  local sha n_a s_a n_b s_b fleet all_s='' fleet_s='' all_b='' fleet_b=''
  printf '%-10s %7s %7s %9s %9s  %s\n' commit changed picked sec_before sec_after "(after = second outdir)"
  while read -r sha; do
    [ -f "$a/$sha.picked" ] || continue
    n_a=$(grep -c . "$a/$sha.picked" || true)
    s_a=$(seconds "$w" <"$a/$sha.picked")
    n_b=- s_b=-
    if [ -n "$b" ] && [ -f "$b/$sha.picked" ]; then n_b=$(grep -c . "$b/$sha.picked" || true) s_b=$(seconds "$w" <"$b/$sha.picked"); fi
    fleet=$(git -C "$REPO" diff --name-only --no-renames "$sha^" "$sha" | grep -cE "$FLEET_RE" || true)
    printf '%-10s %7s %7s %9s %9s  %s\n' "${sha:0:9}" "$(git -C "$REPO" diff --name-only --no-renames "$sha^" "$sha" | grep -c .)" "$n_a/$n_b" "$s_a" "$s_b" "$([ "$fleet" -gt 0 ] && echo fleet-tool)"
    all_s+="$s_a"$'\n' && [ "$s_b" = - ] || all_b+="$s_b"$'\n'
    [ "$fleet" -gt 0 ] && { fleet_s+="$s_a"$'\n'; [ "$s_b" = - ] || fleet_b+="$s_b"$'\n'; }
  done <"$a/commits"
  echo
  echo "all commits:        first picker median/p90 $(median_p90 <<<"$all_s")${all_b:+, second picker median/p90 $(median_p90 <<<"$all_b")}"
  echo "fleet-tool commits: first picker median/p90 $(median_p90 <<<"$fleet_s")${fleet_b:+, second picker median/p90 $(median_p90 <<<"$fleet_b")}"
  [ -z "$b" ] && return 0
  echo
  echo "files the second picker dropped (commit<TAB>file):"
  while read -r sha; do
    [ -f "$a/$sha.picked" ] && [ -f "$b/$sha.picked" ] || continue
    comm -23 <(sort "$a/$sha.picked") <(sort "$b/$sha.picked") | sed "s/^/${sha:0:9}\t/"
  done <"$a/commits"
  echo "files the second picker added (commit<TAB>file):"
  while read -r sha; do
    [ -f "$a/$sha.picked" ] && [ -f "$b/$sha.picked" ] || continue
    comm -13 <(sort "$a/$sha.picked") <(sort "$b/$sha.picked") | sed "s/^/${sha:0:9}\t/"
  done <"$a/commits"
}

case ${1-} in
  run) shift && cmd_run "$@" ;;
  report) shift && cmd_report "$@" ;;
  *) die "usage: pick-replay.sh run|report (see the header)" ;;
esac
