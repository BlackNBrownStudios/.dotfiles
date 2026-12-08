#!/usr/bin/env bash
# shard.sh - split one fast tier's test files across CI runners, balanced by time.
#
#   shard.sh <unit|integ|editors> <i>/<n> [<list>]
#                                   the files of shard i of n, one a line, heaviest first, relative to tests/;
#                                   `editors` is the files tests/editors.txt names, from both tiers: they
#                                   run in the image's editors stage, which has bun and nvim, and unit and
#                                   integ leave them out, so their shards load the lean stage without those two;
#                                   from <list> (tests/pick.sh output, `-` for stdin) when given,
#                                   where a shard may come out empty, else the whole tier; with
#                                   $SHARD_POOL_SHARDS (k, the matrix's pool_shards) the last k shards
#                                   are pool and each other one runs $SHARD_HOSTED_SPEED times as fast
#   shard.sh --junit <tier> <dir>...
#                                   a weights table, seconds<TAB><tier>/<basename>, from the bats JUnit
#                                   report.xml files under <dir>; the tier is an argument because
#                                   bats names a suite by basename and seven exist in both tiers, and a file in a tool folder (<tier>/<tool>/x.bats) is x.bats, so basenames stay unique per tier
#                                   (editors: the paths tests/editors.txt gives those basenames)
#   shard.sh --merge <table>...
#                                   one table from several, oldest first: a later table's seconds
#                                   replace an earlier one's for a file both list
#   shard.sh --matrix <list> <tier>=<max>...
#                                   the CI fast matrix for <list>, a JSON array of
#                                   {tier, shard, kind, runner, pool_shards}
#                                   (kind is the image stage the shard loads: editors for the editors tier, else lean;
#                                   a pick with no editors file gets no editors shard):
#                                   a tier gets one shard per $SHARD_SECONDS of its picked files'
#                                   predicted seconds, rounded up, at least 1 and at most <max>;
#                                   with no table it gets <max>, since a test count predicts no time;
#                                   each shard also names its runner, "pool" (the workflow's own
#                                   choice) or "hosted" (GitHub-hosted): with $SHARD_HOSTED_FREE (H,
#                                   the hosted slots free account-wide right now, tests/hosted-busy.sh)
#                                   set, hosted takes at most H shards and the rest go to the pool,
#                                   each pool seat going to the tier with the most hosted shards left
#                                   (the earlier tier on a tie) and taking that tier's last hosted
#                                   shard; unset or empty, every shard is pool; with $SHARD_FORK
#                                   non-empty, every shard is hosted (a fork's code never runs on the
#                                   home pool); a tier's pool seats then become up to $SHARD_HOSTED_SPEED
#                                   pool shards each, no more than its uncapped count (one per
#                                   $SHARD_SECONDS) needs, since a pool shard carries 1/speed of a
#                                   hosted one's load; pool_shards is the tier's pool count, for the split above
#
# A shard lists its files heaviest first, the order bats --jobs starts them in once its slots
# are full: sorted by name, a unit shard's heaviest file, fleet_bench.bats (one file then), started two minutes in
# (PR run 42943047319, 2026-11-11 UTC). The same split ran 597s in that run and 415s in main
# run 42944347070, so one run's shard walls are runner noise; the budget is a p90.
# Each file goes whole to one shard: heaviest first, onto the shard that would finish it first
# (LPT; with every shard at one speed, the lightest so far), by the seconds in the table $SHARD_WEIGHTS names. Every main run's
# gate job lays its JUnit times over the table the last one saved (--junit, then --merge; a full run starts it over) and saves it to
# the Actions cache, and the weights job restores the newest (.github/workflows/tests.yml), so it never goes
# stale the way a committed table did. A file the table does not list weighs the seconds it declares (`# shard-seconds: N` in its first lines), else its tier's median,
# and with no table each file weighs its @test count; both are said on stderr, so a skewed
# split shows why. Every file is in exactly one shard whatever the weights are, as long as
# every shard reads the same table. Why: on 2026-11-07 the unit tier took 8m45 of its 10-minute
# cap on one 4-core runner, all of it CPU, so the lever is more runners, not a longer timeout.
set -euo pipefail

DIR=${SHARD_DIR:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
WEIGHTS=${SHARD_WEIGHTS-}
EDITORS=$DIR/editors.txt

die() {
  echo "shard.sh: $*" >&2
  exit 2
}

# pfx <tier>: the table-key prefix of a tier's files; the editors tier spans unit and integ, so its prefix is empty.
pfx() {
  [ "$1" = editors ] || printf '%s/' "$1"
}

# tier_files <tier> <files>: the lines of <files> in <tier>. unit and integ take their own directory's files except the
# ones editors.txt names; editors takes exactly those, from either directory.
tier_files() {
  [ -r "$EDITORS" ] || die "cannot read $EDITORS"
  awk -v tier="$1" '
    FILENAME == ARGV[1] { if (!/^#/ && NF) e[$1] = 1; next }
    tier == "editors" ? ($0 in e) : (index($0, tier "/") == 1 && !($0 in e))
  ' "$EDITORS" <(printf '%s\n' "$2")
}

# The table from JUnit: a <testsuite> line carries its file's path, as bats was given it, and its summed
# test time; the table keeps the basename. Why: in CI bats is given an absolute path, and a table keyed
# "unit//work/tests/unit/x.bats" matched no lookup, so shard unit 24/24 of #4107 got 604 s of
# measured files predicted at 90 s and hit its 10-minute cap (ar-7572).
junit() {
  [ $# -ge 2 ] || die "--junit needs a tier and at least one directory"
  local tier=$1
  shift
  echo "# seconds<TAB>file: summed bats test time per file, from JUnit (tests/shard.sh --junit)"
  find "$@" -name report.xml -type f -exec cat {} + |
    sed -nE 's/^<testsuite name="([^"]*)".* time="([0-9.]+)".*/\2\t\1/p' |
    awk -F'\t' -v tier="$tier/" -v ed="$EDITORS" '
      # The editors tier spans both directories: its files are named in editors.txt, by path.
      BEGIN { if (tier == "editors/") { while ((getline l < ed) > 0) if (l !~ /^#/ && l != "") { b = l; sub(/.*\//, "", b); if (b in path) { print "shard.sh: editors.txt lists two files named " b ", which JUnit cannot tell apart" > "/dev/stderr"; bad = 1; exit 2 } path[b] = l } } }
      { f = $2; sub(/.*\//, "", f); sum[f] += $1 }
      END { if (bad) exit 2; for (f in sum) if (tier != "editors/") printf "%.1f\t%s%s\n", sum[f], tier, f; else if (f in path) printf "%.1f\t%s\n", sum[f], path[f] }' |
    sort -t$'\t' -k2,2
}

[ "${1-}" = --junit ] && {
  shift
  junit "$@"
  exit 0
}

merge() {
  [ $# -ge 1 ] || die "--merge needs at least one table"
  echo "# seconds<TAB>file: the newest of each file's seconds in the tables merged (tests/shard.sh --merge)"
  awk -F'\t' '
    !/^#/ && NF == 2 { w[$2] = $1 } END { for (f in w) printf "%s\t%s\n", w[f], f }' "$@" |
    sort -t$'\t' -k2,2
}

[ "${1-}" = --merge ] && {
  shift
  merge "$@"
  exit 0
}

# weigh <tier> <files>: each file with its weight, "<weight><TAB><file>": the table's seconds, else
# the seconds the file declares in its first lines (`# shard-seconds: N`, for a file main's JUnit
# has not measured yet, such as one just split off another), else the tier's median (1s when it
# lists none of the tier), or its @test count when there is no table. Why a declaration: a half
# split off a 430 s file weighed the 2 s median in the run that adds it, so one shard took it on
# top of a full load and ran past its guard (ar-5740). The table wins once it lists the file, and
# the run says to delete the line.
weigh() {
  local tier=$1 files=$2 med decl p
  p=$(pfx "$tier")
  if [ -n "$WEIGHTS" ]; then
    [ -r "$WEIGHTS" ] || die "cannot read the weights table $WEIGHTS"
    med=$(awk -F'\t' -v tier="$p" '
      !/^#/ && substr($2, 1, length(tier)) == tier { k[$2] = $1 } END { for (f in k) print k[f] }' "$WEIGHTS" | sort -g |
      awk '{ v[NR] = $1 } END { print NR ? (NR % 2 ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2) : 1 }')
    decl=$(cd "$DIR" && while read -r f; do
      d=$(awk 'NR > 15 { exit } match($0, /^# shard-seconds: [0-9.]+/) { sub(/^# shard-seconds: /, ""); print $1; exit }' "$f" 2>/dev/null)
      [ -z "$d" ] || printf '%s\t%s\n' "$d" "$f"
    done <<<"$files")
    awk -F'\t' -v tier="$p" -v med="$med" '
      # The table is keyed <tier>/<basename>, as --junit writes it; a file in a tool folder (<tier>/<tool>/x.bats) is x.bats there. The editors tier (empty prefix) is keyed by path.
      function key(f) { if (tier == "") return f; sub(/^.*\//, "", f); return tier f }
      FILENAME == ARGV[1] { if (!/^#/ && substr($2, 1, length(tier)) == tier) w[$2] = $1; next }
      FILENAME == ARGV[2] { if (NF) d[$2] = $1; next }
      (key($0) in w) { printf "%s\t%s\n", w[key($0)], $0; if ($0 in d) print "shard.sh: " $0 " declares shard-seconds and the table lists it: delete the declaration" > "/dev/stderr"; next }
      ($0 in d) { printf "%s\t%s\n", d[$0], $0; print "shard.sh: " $0 " is not in the table; it weighs its declared " d[$0] "s" > "/dev/stderr"; next }
      { printf "%s\t%s\n", med, $0; print "shard.sh: " $0 " is not in the table; it weighs the median, " med "s" > "/dev/stderr" }
    ' "$WEIGHTS" <(printf '%s\n' "$decl") <(printf '%s\n' "$files")
  else
    echo "shard.sh: no weights table (SHARD_WEIGHTS); each file weighs its @test count" >&2
    (cd "$DIR" && while read -r f; do printf '%s\t%s\n' "$(grep -c '^@test' "$f" || true)" "$f"; done <<<"$files")
  fi
}

# lpt <n>: the split of "<weight><TAB><file>" lines (stdin) into n shards, "<shard><TAB><weight><TAB><file>",
# heaviest first: each file onto the shard whose load would end soonest with it, load over speed,
# the lowest such shard on a tie. The last $SHARD_POOL_SHARDS shards run at speed 1 and the rest at
# $SHARD_HOSTED_SPEED, so with no pool count, every shard pool, or no speed, it is the plain LPT.
# Why speeds: a pool shard runs bats on its pod's one core (tests/cpus.sh) behind a queue and an
# image pull, a hosted one on four. With equal loads, a run's 8 pool shards
# (2026-11-30 07:10Z) ran 180-466 s while the hosted ones ran 85-298 s, and big-pick walls went
# from 291-480 s to 384-623 s (watch dotfiles-gate-budget, runs 46377873989 and 46386750753).
lpt() {
  local k=${SHARD_POOL_SHARDS:-0} speed=${SHARD_HOSTED_SPEED:-1}
  [[ $k =~ ^[0-9]+$ ]] || die "SHARD_POOL_SHARDS '$k' is not a whole number of shards"
  if ! [[ $speed =~ ^[0-9]+(\.[0-9]+)?$ ]] || ! awk -v v="$speed" 'BEGIN { exit !(v > 0) }'; then
    die "SHARD_HOSTED_SPEED '$speed' is not a number above 0"
  fi
  sort -t$'\t' -k1,1gr -k2,2 |
    awk -F'\t' -v n="$1" -v k="$k" -v speed="$speed" '
      BEGIN { for (s = 1; s <= n; s++) v[s] = (s > n - k || k >= n) ? 1 : speed }
      { best = 1; for (s = 2; s <= n; s++) if ((load[s] + $1) / v[s] < (load[best] + $1) / v[best]) best = s
        load[best] += $1; printf "%d\t%s\t%s\n", best, $1, $2 }'
}

# The matrix: one shard per SHARD_SECONDS of a tier's pick. Why: every PR run started all 16
# shards, and of the 47 PR runs after #3053 (2026-11-21), 22 picked under 100 s of unit time yet
# took 16 runners, each paying setup for a near-empty shard. At about 40 runs an hour that queued
# shards for up to 221 s, and the gate read p90 7.4 min (ar-3036).
matrix() {
  [ $# -ge 2 ] || die "usage: shard.sh --matrix <list> <tier>=<max>..."
  [[ ${SHARD_SECONDS-} =~ ^[1-9][0-9]*$ ]] || die "--matrix needs SHARD_SECONDS, a whole number of seconds"
  local picked arg tier max files total n u i t sep="" seats best runner kind fits=0 run=0 speed=${SHARD_HOSTED_SPEED:-1}
  local -a tiers=() ns=() us=() ks=() kinds=()
  [[ ${SHARD_HOSTED_FREE-} =~ ^([0-9]+)?$ ]] || die "SHARD_HOSTED_FREE '$SHARD_HOSTED_FREE' is not a whole number of runners"
  if ! [[ $speed =~ ^[0-9]+(\.[0-9]+)?$ ]] || ! awk -v v="$speed" 'BEGIN { exit !(v > 0) }'; then
    die "SHARD_HOSTED_SPEED '$speed' is not a number above 0"
  fi
  [ -z "$WEIGHTS" ] || [ -r "$WEIGHTS" ] || die "cannot read the weights table $WEIGHTS"
  picked=$(cat -- "$1") || die "cannot read list $1"
  shift
  for arg in "$@"; do
    [[ $arg =~ ^([a-z]+)=([1-9][0-9]*)$ ]] || die "'$arg' is not <tier>=<max>"
    tier=${BASH_REMATCH[1]} max=${BASH_REMATCH[2]}
    [ "$tier" = editors ] || [ -d "$DIR/$tier" ] || die "no tier directory $DIR/$tier"
    files=$(tier_files "$tier" "$picked")
    # No editors file picked: no editors shard, so no pod pulls the larger image for nothing.
    [ "$tier" != editors ] || [ -n "$files" ] || continue
    kind=lean
    [ "$tier" != editors ] || kind=editors
    total=0 n=1 u=1
    # No table, or one that lists no file of the tier (a header-only --junit), predicts no time:
    # its 1 s median would size a full pick to a shard or two that run into the job's cap.
    if [ -n "$files" ] && { [ -z "$WEIGHTS" ] || ! awk -F'\t' -v tier="$(pfx "$tier")" '!/^#/ && substr($2, 1, length(tier)) == tier { found = 1; exit } END { exit !found }' "$WEIGHTS"; }; then
      n=$max u=$max
    elif [ -n "$files" ]; then
      total=$(weigh "$tier" "$files" | awk -F'\t' '{ s += $1 } END { printf "%.0f", s }')
      u=$(((total + SHARD_SECONDS - 1) / SHARD_SECONDS))
      ((u >= 1)) || u=1
      n=$u
      ((n <= max)) || n=$max
    fi
    echo "shard.sh: $tier: $n of at most $max shards for ${total}s predicted, one per ${SHARD_SECONDS}s" >&2
    tiers+=("$tier") ns+=("$n") us+=("$u") ks+=(0) kinds+=("$kind") run=$((run + n))
  done
  # The pool seats: the shards past the hosted slots free right now. Why: GitHub's hosted cap is
  # one for the whole account, and the old split (CI_POOL_SHARDS, a fixed pool count per run) gave
  # every run 36 hosted seats as if it ran alone; on 2026-12-07 at 18:47Z that queued 227 jobs for
  # hosted (a one-shard pick waited 16 minutes) while the home pool sat 84% free. A pool shard is
  # slower (one core, SHARD_HOSTED_SPEED), but a slot now beats a faster one after the queue.
  # Each seat goes to the tier with the most hosted shards left, so no tier is all pool while
  # another has hosted shards to spare; the split then loads a tier's pool shards less.
  if [ -n "${SHARD_FORK-}" ]; then
    seats=0
  elif [ -z "${SHARD_HOSTED_FREE-}" ]; then
    for t in "${!tiers[@]}"; do ks[t]=${ns[t]}; done
    seats=0
  else
    fits=$((10#$SHARD_HOSTED_FREE))
    ((fits <= run)) || fits=$run
    seats=$((run - fits))
  fi
  while ((seats > 0)); do
    best=0
    for t in "${!tiers[@]}"; do ((ns[t] - ks[t] > ns[best] - ks[best])) && best=$t; done
    ((ns[best] - ks[best] > 0)) || break
    ks[best]=$((ks[best] + 1)) seats=$((seats - 1))
  done
  # A tier's pool seats become up to speed pool shards each, no more than its uncapped count
  # needs. Why: <max> counts hosted shards, and a pool shard runs on one core at 1/speed of a hosted
  # one's pace. With all 39 shards of a full pick on the pool, each unit shard carried 689 of the
  # pick's 22039 predicted seconds and 17 of them hit the job's 10-minute cap on both tries of
  # PR #4893 (run 47910697827, 2026-12-07).
  for t in "${!tiers[@]}"; do
    ((ks[t] > 0)) || continue
    n=$(awk -v k="${ks[t]}" -v v="$speed" 'BEGIN { printf "%d", k * v }')
    u=$((us[t] - (ns[t] - ks[t])))
    ((u >= ks[t])) || u=${ks[t]}
    ((n <= u)) || n=$u
    ((n >= ks[t])) || n=${ks[t]}
    run=$((run + n - ks[t])) ns[t]=$((ns[t] + n - ks[t])) ks[t]=$n
  done
  # GitHub runs at most 256 jobs of one matrix and fails the run past that.
  ((run <= 256)) || die "the matrix has $run shards, past GitHub's 256 jobs a matrix: lower a <max> or SHARD_HOSTED_SPEED"
  [ -z "${SHARD_HOSTED_FREE-}" ] || [ -n "${SHARD_FORK-}" ] || {
    seats=0
    for t in "${!tiers[@]}"; do seats=$((seats + ks[t])); done
    echo "shard.sh: hosted has $((10#$SHARD_HOSTED_FREE)) slots free; this pick has $run shards, $((run - seats)) hosted and $seats on the pool" >&2
    for t in "${!tiers[@]}"; do echo "shard.sh: ${tiers[t]}: the last ${ks[t]} of ${ns[t]} shards on the pool, the rest hosted" >&2; done
  }
  printf '['
  for t in "${!tiers[@]}"; do
    for ((i = 1; i <= ns[t]; i++)); do
      runner=hosted
      ((i <= ns[t] - ks[t])) || runner=pool
      printf '%s{"tier":"%s","shard":"%d/%d","kind":"%s","runner":"%s","pool_shards":%d}' "$sep" "${tiers[t]}" "$i" "${ns[t]}" "${kinds[t]}" "$runner" "${ks[t]}"
      sep=,
    done
  done
  printf ']\n'
}

[ "${1-}" = --matrix ] && {
  shift
  matrix "$@"
  exit 0
}

[ $# -eq 2 ] || [ $# -eq 3 ] || die "usage: shard.sh <unit|integ|editors> <i>/<n> [<list>] | --junit <tier> <dir>... | --merge <table>... | --matrix <list> <tier>=<max>..."
tier=$1 spec=$2 list=${3-}
[[ $spec =~ ^([0-9]+)/([0-9]+)$ ]] || die "shard '$spec' is not <i>/<n>"
i=$((10#${BASH_REMATCH[1]})) n=$((10#${BASH_REMATCH[2]}))
((n >= 1 && i >= 1 && i <= n)) || die "shard $spec is out of range"
[ "$tier" = editors ] || [ -d "$DIR/$tier" ] || die "no tier directory $DIR/$tier"

if [ -n "$list" ]; then
  files=$(cat -- "$list") || die "cannot read list $list"
  files=$(tier_files "$tier" "$files")
  [ -n "$files" ] || exit 0
else
  if [ "$tier" = editors ]; then
    files=$(tier_files editors "$(cat -- "$EDITORS")")
  else
    files=$(cd "$DIR" && shopt -s nullglob && printf '%s\n' "$tier"/*.bats "$tier"/*/*.bats)
    files=$(tier_files "$tier" "$files")
  fi
  [ -n "$files" ] || die "tier $tier has no .bats files"
fi

unit=s
[ -n "$WEIGHTS" ] || unit=' tests'
weighed=$(weigh "$tier" "$files")

split=$(lpt "$n" <<<"$weighed")
where=
if [ -n "${SHARD_POOL_SHARDS-}" ]; then
  where=", a hosted shard"
  ((i <= n - 10#$SHARD_POOL_SHARDS)) || where=", a pool shard"
fi
out=$(awk -F'\t' -v i="$i" -v tag="$tier $spec" -v unit="$unit" -v where="$where" '
    $1 == i { print $3; k++; load += $2 }
    { all += $2 }
    END { printf "shard.sh: %s: %d files, predicted %.0f%s of %.0f%s%s\n", tag, k, load, unit, all, unit, where > "/dev/stderr" }
  ' <<<"$split")

[ -n "$out" ] || [ -n "$list" ] || die "shard $spec of $tier has no files"
[ -n "$out" ] || exit 0
printf '%s\n' "$out"
