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
#                                   a suite marked cut="true" (--unfinished) gives a third field, cut
#   shard.sh --merge <table>...
#                                   one table from several, oldest first: a later table's seconds
#                                   replace an earlier one's for a file both list, except a cut
#                                   line's, which only raises them
#   shard.sh --unfinished <wall> <jobs> <junit dir> <file>...
#                                   a JUnit report of each <file> a bats run stopped at its deadline
#                                   did not finish, marked cut (tests/Makefile test-files)
#   shard.sh --matrix <list> <tier>=<max>...
#                                   the CI fast matrix for <list>, a JSON array of
#                                   {tier, shard, kind, runner, pool_shards}
#                                   (kind is the image stage the shard loads: editors for the editors tier, else lean;
#                                   a pick with no editors file gets no editors shard):
#                                   a tier gets one shard per $SHARD_SECONDS of its picked files'
#                                   predicted seconds, rounded up, at least 1 and at most <max>;
#                                   with no table it gets <max>, since a test count predicts no time;
#                                   each shard also names its runner, "pool" (the workflow's own
#                                   choice) or "hosted" (GitHub-hosted): the hosted room is
#                                   $SHARD_HOSTED_FREE (H, the hosted slots free account-wide right
#                                   now, tests/hosted-busy.sh) when set, else none; hosted takes that
#                                   room first, and each shard past it goes to the side with the
#                                   shorter line by $SHARD_LINES, "<hosted waiting> <hosted slots>
#                                   <pool waiting> <pool running> <pool planned>" (unset: to the pool), with no cap
#                                   on either, each pool seat going to the tier with the most hosted shards left (the
#                                   earlier tier on a tie) and taking that tier's last hosted shard;
#                                   with it unset, every shard is pool; with $SHARD_FORK non-empty,
#                                   every shard is hosted (a fork's code never runs on the home pool);
#                                   pool_shards is the tier's pool count, for the split above;
#                                   with $SHARD_POOL_SECONDS (B) set, a tier with pool shards gets
#                                   more of them until each carries at most B of its load at
#                                   speed 1, up to three times its <max> and never past the pool
#                                   shards a full pick holds (the <max>es summed),
#                                   and with the split on, a tier the pool cannot grow to B gets
#                                   hosted shards for the rest (one per $SHARD_HOSTED_SPEED x B of load);
#                                   with B and the split on (H set), a tier keeps one hosted
#                                   shard for each of its picked files that weighs more than B, a
#                                   pool seat it cannot take going to the next tier, and the split
#                                   puts such a file on a hosted shard whenever the tier has one
#
# A shard lists its files heaviest first, the order bats --jobs starts them in once its slots
# are full: sorted by name, a unit shard's heaviest file, fleet_bench.bats (one file then), started two minutes in
# (PR run 42943047319, 2026-11-11 UTC). The same split ran 597s in that run and 415s in main
# run 42944347070, so one run's shard walls are runner noise; the budget is a p90.
# Each file goes whole to one shard: heaviest first, onto the shard that would finish it first
# (LPT; with every shard at one speed, the lightest so far), by the seconds in the table $SHARD_WEIGHTS names. Every main run's
# gate job lays its JUnit times over the table the last one saved (--junit, then --merge; a full run starts it over) and saves it to
# the `shard-weights` artifact, and the weights job downloads the newest (.github/workflows/tests.yml), so it never goes
# stale the way a committed table did. A file the table does not list weighs the seconds it declares (`# shard-seconds: N` in its first lines), else its tier's p90,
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
    sed -nE 's/^<testsuite name="([^"]*)".* time="([0-9.]+)"( cut="true")?.*/\2\t\1\t\3/p' |
    awk -F'\t' -v tier="$tier/" -v ed="$EDITORS" '
      # The editors tier spans both directories: its files are named in editors.txt, by path.
      BEGIN { if (tier == "editors/") { while ((getline l < ed) > 0) if (l !~ /^#/ && l != "") { b = l; sub(/.*\//, "", b); if (b in path) { print "shard.sh: editors.txt lists two files named " b ", which JUnit cannot tell apart" > "/dev/stderr"; bad = 1; exit 2 } path[b] = l } } }
      { f = $2; sub(/.*\//, "", f); sum[f] += $1; if ($3 != "") cut[f] = "\tcut" }
      END { if (bad) exit 2; for (f in sum) if (tier != "editors/") printf "%.1f\t%s%s%s\n", sum[f], tier, f, cut[f]; else if (f in path) printf "%.1f\t%s%s\n", sum[f], path[f], cut[f] }' |
    sort -t$'\t' -k2,2
}

[ "${1-}" = --junit ] && {
  shift
  junit "$@"
  exit 0
}

# A cut line (--junit of a run stopped at its deadline) holds an estimate of the time a file ran
# before the stop, so it only raises the file's seconds: the run that finishes the file measures it.
# A 0 s cut line (a file still queued at the stop) adds nothing: listed at 0, the file would weigh
# nothing and pull the tier p90 down (review, ar-7879).
merge() {
  [ $# -ge 1 ] || die "--merge needs at least one table"
  echo "# seconds<TAB>file: the newest of each file's seconds in the tables merged (tests/shard.sh --merge)"
  awk -F'\t' '
    /^#/ { next }
    NF == 2 { w[$2] = $1 }
    NF == 3 && $3 == "cut" && $1 + 0 > 0 && (!($2 in w) || $1 + 0 > w[$2] + 0) { w[$2] = $1 }
    END { for (f in w) printf "%s\t%s\n", w[f], f }' "$@" |
    sort -t$'\t' -k2,2
}

[ "${1-}" = --merge ] && {
  shift
  merge "$@"
  exit 0
}

# unfinished <wall> <jobs> <dir> <file>...: for a bats run stopped at its deadline, a JUnit report of
# each <file> no suite under <dir> names (by basename; bats --jobs writes a file's suite only once
# the file finishes). Each suite is marked cut="true" and holds one failing test. bats starts the
# files in the order given (a shard lists them heaviest first), so at the stop the first <jobs>
# unfinished ones are the ones that can have been running: they share the run's slot time, <wall>
# times <jobs>, less the finished suites' time, by @test count, and --merge takes that only as a
# floor, capped at <wall>, which no file can have run past. The rest were still queued and get 0 s,
# which --merge skips. Why: a shard cut at its job timeout uploaded no JUnit, so a file the table underweighed was never timed and was cut again on
# every run (ar-7879).
unfinished() {
  [ $# -ge 4 ] || die "--unfinished needs a wall, a job count, a JUnit dir and at least one file"
  local wall=$1 jobs=$2 dir=$3 f
  shift 3
  [[ $wall =~ ^[0-9]+$ && $jobs =~ ^[1-9][0-9]*$ ]] || die "--unfinished: '$wall' and '$jobs' are not whole seconds and a job count"
  {
    find "$dir" -name report.xml -type f -exec cat {} + 2>/dev/null |
      sed -nE 's/^<testsuite name="([^"]*)".* time="([0-9.]+)".*/done\t\2\t\1/p' || true
    for f in "$@"; do printf 'file\t%s\t%s\n' "$(grep -c '^@test' "$f" 2>/dev/null || true)" "$f"; done
  } | awk -F'\t' -v slots="$((wall * jobs))" -v jobs="$jobs" -v wall="$wall" '
    function base(p) { sub(/.*\//, "", p); return p }
    $1 == "done" { ran += $2; fin[base($3)] = 1; next }
    !(base($3) in fin) && !($3 in seen) { seen[$3] = 1; u[++k] = $3; n[k] = $2 > 0 ? $2 : 1; if (k <= jobs + 0) tests += n[k] }
    END {
      left = slots - ran; if (left < 0) left = 0
      print "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
      print "<testsuites>"
      for (i = 1; i <= k; i++) {
        e = i <= jobs + 0 ? left * n[i] / tests : 0; if (e > wall + 0) e = wall
        s = sprintf("%.1f", e)
        printf "<testsuite name=\"%s\" tests=\"1\" failures=\"1\" errors=\"0\" skipped=\"0\" time=\"%s\" cut=\"true\">\n", u[i], s
        printf "    <testcase classname=\"%s\" name=\"unfinished at the shard deadline\" time=\"%s\"><failure message=\"stopped at the shard deadline before this file finished; its time is an estimate (tests/shard.sh --unfinished)\"/></testcase>\n", u[i], s
        print "</testsuite>"
      }
      print "</testsuites>"
    }'
}

[ "${1-}" = --unfinished ] && {
  shift
  unfinished "$@"
  exit 0
}

# weigh <tier> <files>: each file with its weight, "<weight><TAB><file>": the table's seconds, else
# the seconds the file declares in its first lines (`# shard-seconds: N`, for a file main's JUnit
# has not measured yet, such as one just split off another), else the tier's p90 (1s when it
# lists none of the tier), or its @test count when there is no table. Why a declaration: a half
# split off a 430 s file weighed the 2 s median in the run that adds it, so one shard took it on
# top of a full load and ran past its guard (ar-5740). The table wins once it lists the file, and
# the run says to delete the line. Why the p90, not the median: fleet_dispatch_reap_partial.bats
# weighed the 8.6 s median while its five tests ran about 19 s each, and its shard was cancelled at
# its 600 s timeout (run 46795942717, ar-8051); weighing an unmeasured file high costs balance, never a cancel.
weigh() {
  local tier=$1 files=$2 p90 decl p
  p=$(pfx "$tier")
  if [ -n "$WEIGHTS" ]; then
    [ -r "$WEIGHTS" ] || die "cannot read the weights table $WEIGHTS"
    p90=$(awk -F'\t' -v tier="$p" '
      !/^#/ && substr($2, 1, length(tier)) == tier { k[$2] = $1 } END { for (f in k) print k[f] }' "$WEIGHTS" | sort -g |
      awk '{ v[NR] = $1 } END { print NR ? v[int((NR * 9 + 9) / 10)] : 1 }')
    decl=$(cd "$DIR" && while read -r f; do
      d=$(awk 'NR > 15 { exit } match($0, /^# shard-seconds: [0-9.]+/) { sub(/^# shard-seconds: /, ""); print $1; exit }' "$f" 2>/dev/null)
      [ -z "$d" ] || printf '%s\t%s\n' "$d" "$f"
    done <<<"$files")
    awk -F'\t' -v tier="$p" -v p90="$p90" '
      # The table is keyed <tier>/<basename>, as --junit writes it; a file in a tool folder (<tier>/<tool>/x.bats) is x.bats there. The editors tier (empty prefix) is keyed by path.
      function key(f) { if (tier == "") return f; sub(/^.*\//, "", f); return tier f }
      FILENAME == ARGV[1] { if (!/^#/ && substr($2, 1, length(tier)) == tier) w[$2] = $1; next }
      FILENAME == ARGV[2] { if (NF) d[$2] = $1; next }
      (key($0) in w) { printf "%s\t%s\n", w[key($0)], $0; if ($0 in d) print "shard.sh: " $0 " declares shard-seconds and the table lists it: delete the declaration" > "/dev/stderr"; next }
      ($0 in d) { printf "%s\t%s\n", d[$0], $0; print "shard.sh: " $0 " is not in the table; it weighs its declared " d[$0] "s" > "/dev/stderr"; next }
      { printf "%s\t%s\n", p90, $0; print "shard.sh: " $0 " is not in the table; it weighs the p90, " p90 "s" > "/dev/stderr" }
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
#
# A file heavier than $SHARD_POOL_SECONDS goes only to a hosted shard when the tier has one: the
# table's seconds are mostly hosted timings, and a pool shard runs that one file on one core, 1.3
# times as slow (tests/unit/pick.bats: predicted 383 s, 460 s hosted, about 600 s on a pool pod),
# so it alone reaches the 10 minute guard however light the rest of its shard is. Load over speed
# hid that: a hosted shard at speed 3 takes the heaviest file first only while it is the soonest
# to finish, and a tier with no hosted shard left put it on the pool.
lpt() {
  local k=${SHARD_POOL_SHARDS:-0} speed=${SHARD_HOSTED_SPEED:-1} budget=${SHARD_POOL_SECONDS-}
  [[ $k =~ ^[0-9]+$ ]] || die "SHARD_POOL_SHARDS '$k' is not a whole number of shards"
  [[ -z $budget || $budget =~ ^[1-9][0-9]*$ ]] || die "SHARD_POOL_SECONDS '$budget' is not a whole number of seconds"
  # With no table a file weighs its @test count, not seconds, and --matrix counts no heavy file.
  [ -n "$WEIGHTS" ] || budget=
  if ! [[ $speed =~ ^[0-9]+(\.[0-9]+)?$ ]] || ! awk -v v="$speed" 'BEGIN { exit !(v > 0) }'; then
    die "SHARD_HOSTED_SPEED '$speed' is not a number above 0"
  fi
  sort -t$'\t' -k1,1gr -k2,2 |
    awk -F'\t' -v n="$1" -v k="$k" -v speed="$speed" -v budget="$budget" '
      BEGIN { for (s = 1; s <= n; s++) { pool[s] = s > n - k || k >= n; v[s] = pool[s] ? 1 : speed } }
      { heavy = budget != "" && $1 + 0 > budget + 0 && k < n
        best = 0
        for (s = 1; s <= n; s++) if (!(heavy && pool[s]) && (!best || (load[s] + $1) / v[s] < (load[best] + $1) / v[best])) best = s
        load[best] += $1; printf "%d\t%s\t%s\n", best, $1, $2 }'
}

# What the pool runs at once, for pool_seats to weigh a line by; it limits nothing.
# measured: 65 of these job pods at once, the 24 h peak to 2026-12-22 (arc-repo-dotfiles-pods*-workflow).
readonly POOL_AT_ONCE=65

# pool_seats <run> -> how many of the pick's <run> shards go to the pool; a fork's run has none. Hosted's
# free slots ($SHARD_HOSTED_FREE) fill first. Each shard past them goes to the side with the shorter line,
# the jobs waiting there over the jobs that side runs at once ($SHARD_LINES), hosted on a tie.
# - Pool jobs waiting: its line is those, the shards other runs planned for it and this pick's own, over the
#   jobs it runs. With none running it is not moving, so it gets none.
# - None waiting: the pool starts what it is given, so this pick's own shards are no line, and the planned ones are
#   only past what it runs at once. No job says how many that is until one waits, so it is $POOL_AT_ONCE, or the
#   jobs running there when more. A pool within that has no line and wins a tie.
# Without $SHARD_LINES they all go to the pool. A shard takes about as long on either side (median 106 s hosted,
# 99 s pool, 2026-12-22), so the lines need no speed factor.
pool_seats() {
  local run=$1 free=$((10#${SHARD_HOSTED_FREE:-0})) over hosted_waiting hosted_slots waiting running planned line rate own h=0 k=0
  if [ -n "${SHARD_FORK-}" ] || ((free >= run)); then echo 0; return; fi
  over=$((run - free))
  if [ -z "${SHARD_LINES-}" ]; then echo "$over"; return; fi
  read -r hosted_waiting hosted_slots waiting running planned <<<"$SHARD_LINES"
  if ((waiting > 0)); then
    line=$((waiting + planned)) rate=$running own=1
  else
    rate=$((running > POOL_AT_ONCE ? running : POOL_AT_ONCE)) own=0
    line=$((running + planned - rate))
  fi
  while ((h + k < over)); do
    if ((line > 0 && (hosted_waiting + h + 1) * rate <= (line + own * (k + 1)) * hosted_slots)); then
      h=$((h + 1))
    else
      k=$((k + 1))
    fi
  done
  echo "$k"
}

# pool_ceiling <full> -> how many pool shards the pool budget's growth may split one run into: a full
# pick's with a live hosted count (load past that gets added hosted shards, which queue there when no
# slot is free), or -1, no limit, with no count. It bounds one run's split, never what other runs
# leave the pool (ar-6373).
pool_ceiling() {
  if [ -n "${SHARD_HOSTED_FREE-}" ]; then echo "$1"; else echo -1; fi
}


# The matrix: one shard per SHARD_SECONDS of a tier's pick. Why: every PR run started all 16
# shards, and of the 47 PR runs after #3053 (2026-11-21), 22 picked under 100 s of unit time yet
# took 16 runners, each paying setup for a near-empty shard. At about 40 runs an hour that queued
# shards for up to 221 s, and the gate read p90 7.4 min (ar-3036).
matrix() {
  [ $# -ge 2 ] || die "usage: shard.sh --matrix <list> <tier>=<max>..."
  [[ ${SHARD_SECONDS-} =~ ^[1-9][0-9]*$ ]] || die "--matrix needs SHARD_SECONDS, a whole number of seconds"
  local picked arg tier max files total n i t sep="" seats wanted over best runner kind weighed heavy run=0 full=0
  local -a tiers=() ns=() ks=() kinds=() totals=() maxes=() heavies=()
  [[ ${SHARD_HOSTED_FREE-} =~ ^([0-9]+)?$ ]] || die "SHARD_HOSTED_FREE '$SHARD_HOSTED_FREE' is not a whole number of runners"
  [[ ${SHARD_LINES-} =~ ^([0-9]+\ [1-9][0-9]*\ [0-9]+\ [0-9]+\ [0-9]+)?$ ]] || die "SHARD_LINES '$SHARD_LINES' is not <hosted waiting> <hosted slots> <pool waiting> <pool running> <pool planned>"
  [[ -z ${SHARD_POOL_SECONDS-} || $SHARD_POOL_SECONDS =~ ^[1-9][0-9]*$ ]] || die "SHARD_POOL_SECONDS '$SHARD_POOL_SECONDS' is not a whole number of seconds"
  [ -z "$WEIGHTS" ] || [ -r "$WEIGHTS" ] || die "cannot read the weights table $WEIGHTS"
  picked=$(cat -- "$1") || die "cannot read list $1"
  shift
  for arg in "$@"; do
    [[ $arg =~ ^([a-z]+)=([1-9][0-9]*)$ ]] || die "'$arg' is not <tier>=<max>"
    tier=${BASH_REMATCH[1]} max=${BASH_REMATCH[2]}
    # A full pick is every tier named at its max, editors too: a run that picks no editors file
    # leaves that room to hosted, so it holds no more hosted seats than a full run would.
    full=$((full + max))
    [ "$tier" = editors ] || [ -d "$DIR/$tier" ] || die "no tier directory $DIR/$tier"
    files=$(tier_files "$tier" "$picked")
    # No editors file picked: no editors shard, so no pod pulls the larger image for nothing.
    [ "$tier" != editors ] || [ -n "$files" ] || continue
    kind=lean
    [ "$tier" != editors ] || kind=editors
    total=0 n=1 heavy=0
    # No table, or one that lists no file of the tier (a header-only --junit), predicts no time:
    # its 1 s default would size a full pick to a shard or two that run into the job's cap.
    if [ -n "$files" ] && { [ -z "$WEIGHTS" ] || ! awk -F'\t' -v tier="$(pfx "$tier")" '!/^#/ && substr($2, 1, length(tier)) == tier { found = 1; exit } END { exit !found }' "$WEIGHTS"; }; then
      n=$max
    elif [ -n "$files" ]; then
      weighed=$(weigh "$tier" "$files")
      total=$(awk -F'\t' '{ s += $1 } END { printf "%.0f", s }' <<<"$weighed")
      # Its heavy files, counted only with the runner split on: they keep hosted shards (below).
      [ -z "${SHARD_POOL_SECONDS-}" ] || [ -z "${SHARD_HOSTED_FREE-}" ] || [ -n "${SHARD_FORK-}" ] ||
        heavy=$(awk -F'\t' -v B="$SHARD_POOL_SECONDS" '$1 + 0 > B + 0 { k++ } END { print k + 0 }' <<<"$weighed")
      n=$(((total + SHARD_SECONDS - 1) / SHARD_SECONDS))
      ((n >= 1)) || n=1
      ((n <= max)) || n=$max
    fi
    echo "shard.sh: $tier: $n of at most $max shards for ${total}s predicted, one per ${SHARD_SECONDS}s" >&2
    tiers+=("$tier") ns+=("$n") ks+=(0) kinds+=("$kind") totals+=("$total") maxes+=("$max") heavies+=("$heavy") run=$((run + n))
  done
  # The pool seats (pool_seats): the shards past the hosted room that the pool starts sooner. The room is the hosted slots free
  # right now when the weights job read them (SHARD_HOSTED_FREE). Why: GitHub's hosted cap is one
  # for the whole account, and a room fixed per run gave every run 36 hosted
  # seats as if it ran alone; on 2026-12-07 at 18:47Z that queued 227 jobs for hosted (a one-shard
  # pick waited 16 minutes) while the home pool sat 84% free. No count caps the pool,
  # and a full hosted does not send every shard there: on 2026-12-22 runs planned at 17:20Z put 56 of
  # 59 shards on a pool with 170 to 400 jobs waiting, and hosted then sat idle (ar-11395). Each seat goes to the tier with the most
  # hosted shards left, so no tier is all pool while another has hosted shards to spare; the split
  # then loads a tier's pool shards less.
  # A file heavier than the pool budget runs hosted (lpt): a tier keeps one hosted shard for each
  # such file it picked (its floor), so the split has one to put it on, and a pool seat it cannot
  # take goes to the next tier. Only with the runner split on (the hosted count set): unset,
  # every shard runs where &job-pod says. A kept shard is hosted past the room above, so a run can
  # hold more hosted shards than the count leaves it: that queue time is outside the guard, where a
  # heavy file on the pool is a cut. Why: a pick whose unit shards all went to the pool put
  # tests/unit/pick.bats (383 s predicted) on a one-core pod, where it ran about 600 s and hit the
  # guard, and fleet_dispatch_run_holds_part2 (1,220 s) cannot finish on one core at all
  # (fix-ci-pool-fast-shards-are-cut-at-the-1). Why the next tier: the floor used to take its seats
  # back after they were given, so integ and editors stayed hosted with hosted full; runs
  # 48212213827 and 48212092763 (2026-12-09) each read 15 slots free and sent 33 shards hosted,
  # 7 of them integ and editors, and 9 waited over two minutes for a slot.
  seats=$(pool_seats "$run")
  wanted=$seats
  while ((seats > 0)); do
    best=-1
    for t in "${!tiers[@]}"; do
      ((ns[t] - ks[t] > heavies[t])) || continue
      ((best >= 0 && ns[t] - ks[t] <= ns[best] - ks[best])) || best=$t
    done
    ((best >= 0)) || break
    ks[best]=$((ks[best] + 1)) seats=$((seats - 1))
  done
  ((wanted == 0)) || for t in "${!tiers[@]}"; do
    ((heavies[t] > 0 && ns[t] - ks[t] <= heavies[t])) || continue
    echo "shard.sh: ${tiers[t]}: keeps $((ns[t] - ks[t])) of its ${ns[t]} shards hosted, one per picked file heavier than the pool budget of ${SHARD_POOL_SECONDS}s$( ((heavies[t] <= ns[t])) || echo "; its ${heavies[t]} such files share them")" >&2
  done
  # The pool budget: with $SHARD_POOL_SECONDS (B) set, a tier with pool shards gets more of them
  # until its load per speed unit (predicted seconds over hosted shards times
  # $SHARD_HOSTED_SPEED plus pool shards) is at most B, past its <max> up to three times it. Why: a
  # pool shard runs bats on one core (tests/cpus.sh), and its <max> was sized for a mostly hosted
  # run; on 2026-12-07 at 18:50Z a full unit pick put 24 pool shards at about
  # 520 s predicted against the 600 s guard, and 16-21% of pool unit shards were cut there each
  # hour after, against 8% before (ar-7879). A tier the table cannot size (total 0) keeps its count.
  # The growth stops at a full pick's shards: #4896's first runs split one run into 80 pool shards
  # (ar-6373), so with a live hosted count a pick never holds more pool shards than a full one would (the
  # <max>es summed; -1 with no count, no limit): the
  # load that growth cannot place goes to more hosted shards (below), not onto an over-budget pool shard.
  if [ -n "${SHARD_POOL_SECONDS-}" ] && [ -z "${SHARD_FORK-}" ]; then
    local speed=${SHARD_HOSTED_SPEED:-1} want need cap extra left=-1
    if ! [[ $speed =~ ^[0-9]+(\.[0-9]+)?$ ]] || ! awk -v v="$speed" 'BEGIN { exit !(v > 0) }'; then
      die "SHARD_HOSTED_SPEED '$speed' is not a number above 0"
    fi
    left=$(pool_ceiling "$full")
    ((left < 0)) || for t in "${!tiers[@]}"; do left=$((left - ks[t])); done
    for t in "${!tiers[@]}"; do
      ((ks[t] > 0 && totals[t] > 0)) || continue
      want=$(awk -v T="${totals[t]}" -v B="$SHARD_POOL_SECONDS" -v h="$((ns[t] - ks[t]))" -v s="$speed" \
        'BEGIN { p = T / B - h * s; n = int(p); if (n < p) n++; print n }')
      ((want > ks[t])) || continue
      need=$want cap=$((3 * maxes[t] - (ns[t] - ks[t])))
      ((need <= cap)) || need=$cap
      ((left < 0 || need <= ks[t] + left)) || need=$((ks[t] + left))
      ((left < 0)) || left=$((left - (need - ks[t])))
      run=$((run + need - ks[t])) ns[t]=$((ns[t] + need - ks[t])) ks[t]=$need
      if ((need == want)); then
        echo "shard.sh: ${tiers[t]}: $need pool shards to keep each at most ${SHARD_POOL_SECONDS}s of ${totals[t]}s predicted, $((ns[t] - ks[t])) hosted at ${speed}x" >&2
      else
        # The pool cannot grow to the budget: hosted shards take the load it cannot carry, however
        # many that takes, only with the runner split on (as the floor above). Why: a main run
        # with hosted full gave integ its 7 pool shards at 452 s predicted each, 13 wanted, and
        # three were cut at 576-581 s (run 48252293052, 2026-12-09); a pool shard ran 1.1 times
        # its predicted seconds there (tail 2.5), a hosted one 0.3, and a hosted shard queued past
        # the free slots waits outside the guard. A tier stops at three times its max in all, as
        # its pool growth does, so a huge pick cannot flood the hosted cap.
        extra=0
        if [ -n "${SHARD_HOSTED_FREE-}" ]; then
          extra=$(awk -v T="${totals[t]}" -v B="$SHARD_POOL_SECONDS" -v k="$need" -v h="$((ns[t] - ks[t]))" -v s="$speed" -v room="$((3 * maxes[t] - ns[t]))" \
            'BEGIN { p = (T / B - k) / s - 1e-9; n = int(p); if (n < p) n++; e = n > h ? n - h : 0; print (e > room ? (room > 0 ? room : 0) : e) }')
          run=$((run + extra)) ns[t]=$((ns[t] + extra))
        fi
        echo "shard.sh: ${tiers[t]}: $need pool shards, where $want would keep each at most ${SHARD_POOL_SECONDS}s of ${totals[t]}s predicted, $((ns[t] - ks[t])) hosted at ${speed}x; a full pick's pool seats or three times the max hold it there$( ((extra == 0)) || echo "; hosted shards added for the rest: $extra")" >&2
      fi
    done
  fi
  [ -z "${SHARD_HOSTED_FREE-}" ] || [ -n "${SHARD_FORK-}" ] || {
    seats=0
    for t in "${!tiers[@]}"; do seats=$((seats + ks[t])); done
    over=$((run - seats - 10#$SHARD_HOSTED_FREE))
    echo "shard.sh: hosted has $((10#$SHARD_HOSTED_FREE)) slots free; this pick has $run shards, $((run - seats)) hosted$( ((over <= 0)) || echo " ($over past the free slots)") and $seats on the pool" >&2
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
# A pool shard over $SHARD_POOL_SECONDS says so and names its heaviest file: --matrix sizes the
# pool to the budget (and adds hosted shards for what the pool ceiling cannot carry), so only a
# file too heavy for any pool shard, the 3x cap, or a tier with the runner split off gets here; the
# fix is to split that file.
budget=
[ "$where" != ", a pool shard" ] || budget=${SHARD_POOL_SECONDS-}
out=$(awk -F'\t' -v i="$i" -v tag="$tier $spec" -v unit="$unit" -v where="$where" -v budget="$budget" '
    $1 == i { print $3; k++; load += $2; if (k == 1) { top = $3; topw = $2 } }
    { all += $2 }
    END { printf "shard.sh: %s: %d files, predicted %.0f%s of %.0f%s%s\n", tag, k, load, unit, all, unit, where > "/dev/stderr"
      if (budget != "" && load > budget + 0) printf "shard.sh: %s: over the pool budget of %ss; its heaviest file, %s, weighs %.0f%s\n", tag, budget, top, topw, unit > "/dev/stderr" }
  ' <<<"$split")

[ -n "$out" ] || [ -n "$list" ] || die "shard $spec of $tier has no files"
[ -n "$out" ] || exit 0
printf '%s\n' "$out"
