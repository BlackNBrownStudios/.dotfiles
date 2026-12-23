# shellcheck shell=bash
# pick-trace.sh - the function trace pick (plan ci-queue-run-pick P5), on top of .local/lib/test-pick.sh, which
# its callers source first: tests/pick.sh when it is given a map (PICK_FN_MAP), and tests/fn-trace.sh,
# which builds the map. Only those two use it, so it sits beside them.

# The function trace (plan ci-queue-run-pick P5). A full run records which repo functions each test
# file's run called (tests/run-bats.sh FN_TRACE, tests/helpers/fn-trace/hook.bash), tests/fn-trace.sh
# turns that into a map, and pick.sh, given it (PICK_FN_MAP), picks for a change to these files only
# the tests whose run called a function the change reaches; the read above stays for every other
# file, and for these whenever the map cannot speak for the change (test_pick_trace). Why: every test
# of a fast fleet tool runs its entry, so the read above took a one-line change to start.sh's
# land_brief to 81 fleet_dispatch files, through the one verb `fleet-dispatch run` (P4).
_TEST_PICK_TRACE_RE='^\.local/src/(fleet-dispatch|agent-queue)/'
# The oldest map the pick trusts, in days of commit time between the map's commit and the base. The sweep
# builds one a day, so three lets two failed sweeps pass before the read takes over again; past that the
# files changed since the map (_test_pick_trace_since) grow toward the whole tree anyway (validation).
_TEST_PICK_TRACE_DAYS=${PICK_FN_MAP_DAYS:-3} # mechanism: a safety bound tied to the daily sweep, not an operator choice

# _test_pick_trace_files: the scope's files span() reads, at HEAD: its .sh files and bash entries. An
# entry `agent-core pick bash-entry` cannot judge (exit 64 or 127: older or not built) is kept: an over-read.
_test_pick_trace_files() {
  local f
  git -C "$_TEST_PICK_REPO" ls-tree -r --name-only HEAD 2>/dev/null | { grep -E "$_TEST_PICK_TRACE_RE" || true; } |
    while read -r f; do
      case $f in
        *.sh) echo "$f" ;;
        *) [[ $f =~ $_TEST_PICK_ENTRY_RE ]] || continue
          pick_core bash-entry "$_TEST_PICK_REPO" "$f"
          [ $? = 1 ] || echo "$f" ;;
      esac
    done
}

# _test_pick_trace_tests: `<test>\t<blobs>` for each .bats file of the fast tiers at HEAD, <test> as
# pick.sh names it (under tests/): its blob, then those of the .bash files beside it that it can load:
# each one a line of it with `load` or `.bash` names, or a line of a .bash so counted, and
# setup_suite.bash, which bats loads itself; all of them when such a line builds the name (`load "$x"`, not `load "$dir/common"`).
# A test whose line differs from the map's has changed since the trace was taken. Why by name: 7 of the
# 315 tests in tests/unit load pick.bash, and each change to it marked all 315 (ar-11226).
_test_pick_trace_tests() {
  { git -C "$_TEST_PICK_REPO" ls-tree -r HEAD -- tests/unit tests/integ 2>/dev/null || return 1
    git -C "$_TEST_PICK_REPO" grep -E '(^|[^A-Za-z0-9_])load([^A-Za-z0-9_]|$)|\.bash([^A-Za-z0-9_]|$)' HEAD -- \
      'tests/unit/*.ba[ts]*' 'tests/integ/*.ba[ts]*' 2>/dev/null || [ $? -eq 1 ] # 1: no test loads a file
  } | awk '
    # reach(p): puts in want the .bash files beside p that it names, and those they name.
    function reach(p,   k, l, n) {
      n = split(libs[dir[p]], l, " ")
      for (k = 1; k <= n; k++) if ((p in built || (p, l[k]) in names || l[k] == "setup_suite") && !(l[k] in want)) { want[l[k]]; reach(dir[p] "/" l[k] ".bash") }
    }
    !/^HEAD:/ {
      split($0, a, "\t"); split(a[1], m, " "); p = d = n = a[2]; sub(/\/[^\/]*$/, "", d); sub(/^.*\//, "", n)
      if (p !~ /\.ba(sh|ts)$/) next
      blob[p] = m[3]; dir[p] = d
      if (sub(/\.bash$/, "", n)) { lib[d, n] = m[3]; libs[d] = libs[d] " " n }
      next
    }
    { s = substr($0, 6); i = index(s, ":"); p = substr(s, 1, i - 1); s = substr(s, i + 1)
      if (s ~ /(^|[^A-Za-z0-9_])load[[:space:]]+[^[:space:]]*[$][^[:space:]\/]*([[:space:]]|$)/ || s ~ /([$][A-Za-z0-9_]+|[}*])\.bash/) built[p]
      while (match(s, /[A-Za-z0-9_-]+/)) { w = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH); if ((dir[p], w) in lib) names[p, w] } }
    END { for (p in blob) if (p ~ /\.bats$/) {
      split("", want); reach(p); line = substr(p, 7) "\t" blob[p]
      n = split(libs[dir[p]], l, " ")
      for (k = 1; k <= n; k++) if (l[k] in want) line = line " " lib[dir[p], l[k]]
      print line } }' | sort
}

# _test_pick_trace_sums <dir>: `<file>\t<function>\t<sums>\t<ids>` for each function of the scope's
# files at HEAD, and `<file>\t(top)\t<sums>\t<ids>` for its top-level code, one sum a statement, a
# statement that can stop the script summed with a trailing `!`; <dir>/<id> holds the text summed
# (sha1). A name defined twice in a file has one sum and id each, comma-joined. A file span() cannot
# read is the line `-\t<file>`, first. What a statement is and what stops: agent_core::pick::trace
# (P211; why: plan ci-queue-run-pick P7, a guard such as `|| die` names no stop word).
_test_pick_trace_sums() { _test_pick_trace_files | pick_core trace-sums "$_TEST_PICK_REPO" "$1"; }

# _test_pick_trace_names: for each scope file on stdin, the words a test that reads it as text names it
# by: a .sh file's name (start.sh), an entry's path in its tool (fleet-dispatch/fleet-dispatch), and a
# glob over its directory (fleet-dispatch/lib/*, as dispatch_doc.bats greps lib/*.sh for verbs).
_test_pick_trace_names() {
  sed 's#^\.local/src/##' | awk -F/ 'NF {
    d = $0; sub(/\/[^\/]*$/, "", d); print d "/*"
    if ($NF ~ /\.sh$/) print $NF; else print $0 }'
}

# _test_pick_trace_read <map> <dir>: the map against HEAD, run in <dir> (its sums and tests files) with
# PICK_S0 the changed functions, `<file>\t<func>` a line. Prints `S <test>` for each test the map cannot
# speak for, then either `W <why>` (the map cannot speak for the change) or `H <test>` for each test whose
# run called a function the change reaches and `R <name>` for each function at HEAD that names a changed
# one, to any depth (test_pick_trace).
# A file's top-level code is read by its statements whose sum the map lacks (agent_core::pick::trace_read::topnew), so a new
# default or source line does not send a change to the read when no changed statement names a
# function the change reaches; a statement that can stop the script (a sum ending in `!`), changed
# or gone, or a change to the order of the statements the map and HEAD share, reads all of them, as
# it changes what runs after it. Limits: a statement gone is not read (its text is not in the map), a
# function from outside the scope is not known to stop the script, and neither is a command failing
# under `set -e`, as data flow is out of P5's reach.
_test_pick_trace_read() { pick_core trace-read "$1" "$2" || printf 'W\tagent-core cannot run pick trace-read (status %s)\n' "$?"; }

# _test_pick_trace_since <map sha> <base> <names>: each file outside the scope that changed from the map's
# commit to the base and whose added lines name one of <names> (one a line) or a traced tool (fleet-dispatch,
# agent-queue), one a line. Such a file may call into the scope in a way the trace never saw (a script that
# now runs `agent-queue add`), so the tests that run it are judged by the read (test_pick_trace). A test
# file of the fast tiers and a .bash beside it are left out: their own change since the map already marks
# them (_test_pick_trace_tests' blobs). So is binary media, which no test reads for words; a doc or text
# file stays, as a test that reads one can run what it names (code-review). An added line that is a comment
# calls nothing, and a path into a tool's config (.config/fleet-dispatch/classes.json) is not the tool: read as
# one, that path in tests/helpers/sandbox.bash sent every test back to the read (ar-11226). The paths are named first and
# the diff reads only the rest: in the weights job's blob:none checkout each blob the diff reads is fetched
# (validation; measured on 3 days of main in a blob:none clone: 781 files, 9 MB packed unfiltered, 564 files
# and 6 MB so, about 4 s either way).
_TEST_PICK_TRACE_INERT_RE='\.(png|jpe?g|gif|webp|ico|ttf|otf|woff2?|wav|mp3|ogg|pdf|pb)$'
_test_pick_trace_since() {
  local tools=${_TEST_PICK_TRACE_RE#*\(} list diff added paths=()
  tools=${tools%%\)*}
  list=$(git -C "$_TEST_PICK_REPO" -c core.quotePath=false diff --name-only --no-renames "$1" "$2") || return 1
  mapfile -t paths < <(grep -vE -e "$_TEST_PICK_TRACE_RE" -e '^tests/(unit|integ)/.*\.(bats|bash)$' -e "$_TEST_PICK_TRACE_INERT_RE" <<<"$list" | grep . || true)
  [ ${#paths[@]} -gt 0 ] || return 0
  diff=$(git -C "$_TEST_PICK_REPO" --literal-pathspecs -c core.quotePath=false diff -U0 --no-color --no-ext-diff --no-renames "$1" "$2" -- "${paths[@]}") || return 1
  # Each added line as `<file>\t<line>`, its comment dropped (uncomment; a line of only `//` text here).
  added=$(awk '
    /^\+\+\+ / { f = substr($0, 5); f = f ~ /^b\// ? substr(f, 3) : ""; next }
    /^\+/ && f != "" && !/^\+[[:space:]]*\/\// { print f "\t" substr($0, 2) }' <<<"$diff" | uncomment) || return 1
  PICK_NAMES=$3$'\n'${tools//|/$'\n'} PICK_CONF="[.]config/($tools)([^A-Za-z0-9_-]|\$)" awk '
    BEGIN { n = split(ENVIRON["PICK_NAMES"], a, "\n"); for (i = 1; i <= n; i++) if (a[i] != "") N[a[i]] }
    { i = index($0, "\t"); f = substr($0, 1, i - 1) }
    f != "" && !(f in out) {
      s = substr($0, i + 1)
      gsub(ENVIRON["PICK_CONF"], " ", s)
      while (match(s, /[A-Za-z0-9_:.-]+/)) {
        t = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
        if (t in N) { out[f]; print f; break }
      }
    }' <<<"$added"
}

# test_pick_trace <changed paths> <map>: what the trace map says of the change, for pick.sh. Each
# changed file of the scope span() reads must be changed only inside functions (`agent-core pick touched`),
# each such function must be in the map, and so must each function that changed since the map (its
# sum differs) and names a changed one at HEAD, directly or through other functions, which joins them;
# a top-level statement that changed since the map and names one (_test_pick_trace_read), a scope file
# span() cannot read at HEAD, or a function the map lacks leaves the whole change to the read above. Sets _TEST_PICK_TRACE_WHY, empty when the map speaks for the change, else
# why not; then _TEST_PICK_TRACE_REST (the change less those files: the read above judges it for
# every test), _TEST_PICK_TRACE_HIT (the tests whose run called a function the change reaches),
# _TEST_PICK_TRACE_STALE (the tests the map cannot speak for: changed since the trace, new, never
# traced, or marked by the map, which the read above judges against the whole change) and
# _TEST_PICK_TRACE_NAMED (one ERE for the ways a test names a changed file, _test_pick_trace_names: a
# test that names one reads or sources it, which no trace shows), _TEST_PICK_TRACE_COVERED (those files,
# one a line), _TEST_PICK_TRACE_SHA (the map's commit) and _TEST_PICK_TRACE_SINCE (the files outside the
# scope that changed from the map's commit to the base and name a function that names a changed one, to
# any depth, or a traced tool, _test_pick_trace_since: pick.sh judges the tests that run them as it does a stale one). A map
# whose commit is not in the checkout, or more than _TEST_PICK_TRACE_DAYS older than the base, leaves the
# whole change to the read.
test_pick_trace() {
  local changed=$1 map=$2 l names s0="" covered="" dir out sha base=${TEST_PICK_BASE:-HEAD} map_t base_t
  _TEST_PICK_TRACE_WHY="" _TEST_PICK_TRACE_REST=$changed _TEST_PICK_TRACE_HIT="" _TEST_PICK_TRACE_STALE="" _TEST_PICK_TRACE_NAMED="" _TEST_PICK_TRACE_COVERED=""
  _TEST_PICK_TRACE_SHA="" _TEST_PICK_TRACE_SINCE=""
  while read -r l; do
    [ -n "$l" ] || continue
    case $l in
      *.sh) ;;
      *) [[ $l =~ $_TEST_PICK_ENTRY_RE ]] || continue
        pick_core bash-entry "$_TEST_PICK_REPO" "$l"
        case $? in
          0) ;;
          1) continue ;;
          *) _TEST_PICK_TRACE_WHY="agent-core cannot tell whether $l is a bash entry"; return 0 ;;
        esac ;;
    esac
    names=$(pick_core touched "$_TEST_PICK_REPO" "${TEST_PICK_BASE-}" "$l") || { _TEST_PICK_TRACE_WHY="$l changed outside its functions"; return 0; }
    covered+=$l$'\n'
    [ -z "$names" ] || s0+=$(awk -v f="$l" '{print f "\t" $0}' <<<"$names")$'\n'
  done < <(grep -E "$_TEST_PICK_TRACE_RE" <<<"$changed" || true)
  [ -n "$covered" ] || { _TEST_PICK_TRACE_WHY="no traced file changed"; return 0; }
  [ -s "$map" ] || { _TEST_PICK_TRACE_WHY="the map $map is empty or missing"; return 0; }
  # The map's commit: what changed since it is read below, and its age bounds how much that can be.
  sha=$(sed -n '1s/^# fn-trace \([0-9a-f]\{7,\}\)$/\1/p' "$map")
  if [ -z "$sha" ] || ! git -C "$_TEST_PICK_REPO" cat-file -e "$sha^{commit}" 2>/dev/null; then
    _TEST_PICK_TRACE_WHY="the map's commit ${sha:-(none)} is not in this checkout"; return 0
  fi
  map_t=$(git -C "$_TEST_PICK_REPO" log -1 --format=%ct "$sha" 2>/dev/null) || map_t=
  base_t=$(git -C "$_TEST_PICK_REPO" log -1 --format=%ct "$base" 2>/dev/null) || base_t=
  if ! [[ $map_t =~ ^[0-9]+$ && $base_t =~ ^[0-9]+$ ]]; then
    _TEST_PICK_TRACE_WHY="the commit time of the map or the base cannot be read"; return 0
  fi
  if [ $((base_t - map_t)) -gt $((_TEST_PICK_TRACE_DAYS * 86400)) ]; then
    _TEST_PICK_TRACE_WHY="the map is $(((base_t - map_t) / 86400)) days older than the base, over the $_TEST_PICK_TRACE_DAYS-day limit"; return 0
  fi
  dir=$(mktemp -d "${TMPDIR:-/tmp}/test-pick-trace.XXXXXX")
  if ! _test_pick_trace_sums "$dir" >"$dir/sums" || ! _test_pick_trace_tests >"$dir/tests"; then
    rm -rf "$dir"; _TEST_PICK_TRACE_WHY="the scope could not be read at HEAD"; return 0
  fi
  out=$(PICK_S0=$s0 _test_pick_trace_read "$map" "$dir")
  rm -rf "$dir"
  _TEST_PICK_TRACE_WHY=$(sed -n 's/^W\t//p' <<<"$out")
  [ -z "$_TEST_PICK_TRACE_WHY" ] || return 0
  _TEST_PICK_TRACE_HIT=$(sed -n 's/^H\t//p' <<<"$out" | sort -u)
  _TEST_PICK_TRACE_STALE=$(sed -n 's/^S\t//p' <<<"$out" | sort -u)
  _TEST_PICK_TRACE_COVERED=$covered
  _TEST_PICK_TRACE_SHA=$sha
  _TEST_PICK_TRACE_SINCE=$(_test_pick_trace_since "$sha" "$base" "$(sed -n 's/^R\t//p' <<<"$out")") ||
    { _TEST_PICK_TRACE_WHY="the change from the map's commit to the base cannot be read"; return 0; }
  _TEST_PICK_TRACE_REST=$(grep -vxFf <(printf '%s' "$covered") <<<"$changed" || true)
  _TEST_PICK_TRACE_NAMED=$(_test_pick_trace_names <<<"$covered" | sort -u | pick_core word-re) || true
}
