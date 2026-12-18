# shellcheck shell=bash
# pick-trace.sh - the function trace pick (plan ci-queue-run-pick P5), on top of .local/lib/test-pick.sh, which
# its callers source first: tests/pick.sh when it is given a map (PICK_FN_MAP), and tests/fn-trace.sh,
# which builds the map. Only those two use it, so it sits beside them; test-pick.sh stays under its line cap.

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

# _test_pick_trace_files: the scope's files span() reads, at HEAD: its .sh files and bash entries.
_test_pick_trace_files() {
  local f
  git -C "$_TEST_PICK_REPO" ls-tree -r --name-only HEAD 2>/dev/null | { grep -E "$_TEST_PICK_TRACE_RE" || true; } |
    while read -r f; do
      case $f in
        *.sh) echo "$f" ;;
        *) if [[ $f =~ $_TEST_PICK_ENTRY_RE ]] && _test_pick_bash_entry "$f"; then echo "$f"; fi ;;
      esac
    done
}

# _test_pick_trace_tests: `<test>\t<blobs>` for each .bats file of the fast tiers at HEAD, <test> as
# pick.sh names it (under tests/): its blob, then those of the .bash files beside it, which it can
# load. A test whose line differs from the map's has changed since the trace was taken.
_test_pick_trace_tests() {
  git -C "$_TEST_PICK_REPO" ls-tree -r HEAD -- tests/unit tests/integ 2>/dev/null | awk -F'\t' '
    { split($1, m, " "); d = $2; sub(/\/[^\/]*$/, "", d)
      if ($2 ~ /\.bash$/) lib[d] = lib[d] " " m[3]
      else if ($2 ~ /\.bats$/) { blob[$2] = m[3]; dir[$2] = d } }
    END { for (p in blob) print substr(p, 7) "\t" blob[p] lib[dir[p]] }' | sort
}

# _TEST_PICK_TOP_AWK: top(f) writes file f's lines after span(), a function's to its id's file (sid)
# and each top-level statement's to t<f>.<n>, with one index line a statement (_test_pick_trace_sums).
# A statement is a line less its comment, with the lines that go on it (after one ending in `\`,
# `|`, `&&` or `||`, or inside a quote, heredoc or `$( )` it opened), led by the first lines of the
# blocks around it (each opener less indented above it, and one at its indent keep() says the line
# stays in), so a changed `if` or `case` line changes the sum of each statement inside it. A sum
# ends in `!` when its own lines name exit, return, exec, break, continue or set, or a function of
# the scope that can stop the script (stops()), which change whether what follows runs
# (_test_pick_trace_read). Why: plan ci-queue-run-pick P7; a guard such as `|| die` names no stop word.
_TEST_PICK_TOP_AWK='
  # stops(): stopn[w] for exit, exec and each function of the scope whose body names one, to any depth.
  function stops(   f, i, s, w, m, j, id, more) {
    stopn["exit"]; stopn["exec"]
    do {
      more = 0
      for (f = 1; f <= nf; f++) if (!bad[f]) for (i = 1; i <= n[f]; i++) {
        if (!((f, i) in sid)) continue
        id = sid[f, i]; if (id in stopid) continue
        s = line[f, i]; if ((f, i) in CC) s = substr(s, 1, CC[f, i] - 1)
        m = split(s, w, /[^A-Za-z0-9_-]+/)
        for (j = 1; j <= m; j++) if (w[j] in stopn) break
        if (j > m) continue
        stopid[id]; more = 1; m = split(fname[id], w, " "); for (j = 1; j <= m; j++) stopn[w[j]]
      }
    } while (more)
  }
  function keep(o, s) {
    if (s ~ /^[[:space:]]*(then|do|else|elif)([^A-Za-z0-9_]|$)/) return 1
    return o ~ /^[[:space:]]*case[[:space:]].*[[:space:]]in([[:space:]]*(#.*)?)?$/ && s !~ /^[[:space:]]*esac([^A-Za-z0-9_]|$)/
  }
  function top(f,   sp, u, cont, stop, i, s, out, ind, j, sind, stxt, w, m) {
    for (i = 1; i <= n[f]; i++) {
      s = line[f, i]
      if (!((f, i) in sid) && (f, i) in CC) { s = substr(s, 1, CC[f, i] - 1); sub(/[[:space:]]+$/, "", s) }
      if ((f, i) in sid) { out = sid[f, i]; cont = 0 }
      else if ((f, i) in QL) out = "t" f "." u
      else if (s ~ /^[[:space:]]*(#|$)/) continue
      else if (cont) out = "t" f "." u
      else {
        ind = match(s, /[^[:space:]]/) - 1
        while (sp && (sind[sp] > ind || sind[sp] == ind && !keep(stxt[sp], s))) sp--
        out = "t" f "." (++u)
        if (out != last) { if (last != "") close(last); last = out }
        for (j = 1; j <= sp; j++) print stxt[j] >> out
        sind[++sp] = ind; stxt[sp] = s
      }
      if (out != last) { if (last != "") close(last); last = out }
      print s >> out
      if ((f, i) in sid) continue
      cont = !((f, i) in H) && s ~ /(\\|\||&&)[[:space:]]*$/
      if (s ~ /(^|[^A-Za-z0-9_-])(exit|return|exec|break|continue|set)([^A-Za-z0-9_-]|$)/) stop[u] = 1
      m = split(s, w, /[^A-Za-z0-9_-]+/); for (j = 1; j <= m; j++) if (w[j] in stopn) stop[u] = 1
    }
    for (j = 1; j <= u; j++) print "t" f "." j "\t" name[f] "\t(top)" (j in stop ? "\t!" : "") > "index"
  }
'

# _test_pick_trace_sums <dir>: `<file>\t<function>\t<sums>\t<ids>` for each function of the scope's
# files at HEAD, and `<file>\t(top)\t<sums>\t<ids>` for its top-level code, one sum a statement;
# <dir>/<id> holds the text summed (sha1). A name defined twice in a file has one sum and id each,
# comma-joined. A file span() cannot read is the line `-\t<file>`.
_test_pick_trace_sums() {
  local dir=$1 f k=0 files=() srcs=()
  while read -r f; do
    [ -n "$f" ] || continue
    k=$((k + 1))
    git -C "$_TEST_PICK_REPO" show "HEAD:$f" >"$dir/src.$k" 2>/dev/null || return 1
    files+=("$f") srcs+=("src.$k")
  done < <(_test_pick_trace_files)
  [ "$k" -gt 0 ] || return 0
  (cd "$dir" && PICK_FILES=$(printf '%s\n' "${files[@]}") awk "$_TEST_PICK_SPAN_AWK$_TEST_PICK_TOP_AWK"'
    # The index comes from the file name, src.<k>: an empty file has no first record to count.
    FNR == 1 { k = substr(FILENAME, 5) + 0 }
    { span(k, FNR, $0); line[k, FNR] = $0; n[k] = FNR }
    END {
      finish(); nf = split(ENVIRON["PICK_FILES"], name, "\n"); stops()
      for (f = 1; f <= nf; f++) {
        if (bad[f]) { print "-\t" name[f] > "index"; continue }
        top(f)
      }
      if (last != "") close(last)
      for (id = 1; id <= ids; id++) if (!bad[ffile[id]]) {
        m = split(fname[id], fn, " ")
        for (j = 1; j <= m; j++) print id "\t" name[ffile[id]] "\t" fn[j] > "index"
      }
      close("index")
    }' "${srcs[@]}") || return 1
  [ -s "$dir/index" ] || return 0
  # The sums by id, then one line a (file, function), its ids in file order.
  (cd "$dir" && awk -F'\t' '$1 != "-" {print $1}' index | sort -u | xargs -r sha1sum --) |
    awk -F'\t' 'NR == FNR { split($0, s, "  "); sum[s[2]] = s[1]; next }
      $1 == "-" { print; next }
      { k = $2 FS $3; sm = sum[$1] $4
        if (k in sums) { sums[k] = sums[k] "," sm; ids[k] = ids[k] "," $1 } else { o[++n] = k; sums[k] = sm; ids[k] = $1 } }
      END { for (i = 1; i <= n; i++) print o[i] FS sums[o[i]] FS ids[o[i]] }' - "$dir/index"
}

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
# A file's top-level code is read by its statements whose sum the map lacks (topnew()), so a new
# default or source line does not send a change to the read when no changed statement names a
# function the change reaches; a statement that can stop the script (a sum ending in `!`), changed
# or gone, or a change to the order of the statements the map and HEAD share, reads all of them, as
# it changes what runs after it. Limits: a statement gone is not read (its text is not in the map), a
# function from outside the scope is not known to stop the script, and neither is a command failing
# under `set -e`, as data flow is out of P5's reach.
_test_pick_trace_read() {
  local map=$1
  [[ $map == /* ]] || map=$PWD/$map
  (cd "$2" && awk -F'\t' "$_TEST_PICK_TOK_AWK"'
    # topnew(<map sums>, <sums>, <ids>): the ids of the statements whose sum the map lacks (counted:
    # two equal statements are two); all when one ending in `!` changed, the statements both hold
    # are in another order (hk, mk), or the map predates P7.
    function topnew(ms, hs, hi,   cnt, kept, a, b, c, m, nh, j, r, stp, hk, mk) {
      m = split(ms, c, ","); for (j = 1; j <= m; j++) cnt[c[j]]++
      nh = split(hs, a, ","); split(hi, b, ",")
      for (j = 1; j <= nh; j++)
        if (cnt[a[j]] > 0) { cnt[a[j]]--; kept[a[j]]++; hk = hk "," a[j] }
        else { r = r "," b[j]; if (a[j] ~ /!$/) stp = 1 }
      for (j in cnt) if (cnt[j] > 0 && j ~ /!$/) stp = 1
      for (j = 1; j <= m; j++) if (kept[c[j]] > 0) { kept[c[j]]--; mk = mk "," c[j] }
      return stp || hk != mk ? hi : substr(r, 2)
    }
    FILENAME == ARGV[1] {
      if ($1 == "F") mapsum[$2 FS $3] = $4
      else if ($1 == "T") mapt[$2] = $3
      else if ($1 == "C") calls[$3 FS $4] = calls[$3 FS $4] "\n" $2
      next
    }
    FILENAME == ARGV[2] {
      if ($1 == "-") { print "W\tspan() cannot read " $2 " at HEAD"; bad = 1; exit }
      k = $1 FS $2; ids[k] = $4
      if (!(k in mapsum) || mapsum[k] != $3) { D[k]; if ($2 == "(top)") ids[k] = topnew((k in mapsum) ? mapsum[k] : "", $3, $4) }
      next
    }
    { if (!($1 in mapt) || mapt[$1] == "-" || mapt[$1] != $2) print "S\t" $1 }
    END {
      if (bad) exit
      n = split(ENVIRON["PICK_S0"], a, "\n")
      for (i = 1; i <= n; i++) if (a[i] != "") {
        split(a[i], kf, "\t"); k = kf[1] FS kf[2]
        if (!(k in mapsum)) { print "W\t" kf[2] " in " kf[1] " is not in the map"; exit }
        inS[k]; if (!(kf[2] in rname)) { rname[kf[2]]; q[++nq] = kf[2] }
      }
      # Who names what, for every function at HEAD: by[w] the functions with a word w that can call
      # (scan()), bb[w] those that build a name from w (`"cmd_$v"`).
      for (k in ids) {
        split("", c); split("", b); m = split(ids[k], il, ",")
        for (j = 1; j <= m; j++) while ((getline ln < il[j]) > 0) scan(ln, c, b)
        for (j = 1; j <= m; j++) close(il[j])
        for (t in c) by[t] = by[t] "\n" k
        for (t in b) bb[t] = bb[t] "\n" k
      }
      # The functions at HEAD that name a changed one, to any depth (rname). One that also changed
      # since the map joins the changed ones: the trace of a test that ran it predates the code that
      # can now take it to the change, through a function that did not change too (validation). Its
      # top-level code, or one new since the map, leaves the change to the read.
      for (qi = 1; qi <= nq; qi++) {
        t = q[qi]; l = by[t]; split("", P); prefixes(t, P); for (p in P) l = l bb[p]
        m = split(l, kl, "\n")
        for (j = 2; j <= m; j++) {
          k = kl[j]; if (k in seen) continue
          seen[k]; split(k, kf, FS)
          if (k in D) {
            if (kf[2] == "(top)") { print "W\ta top-level statement of " kf[1] " changed since the map and names " t; exit }
            if (!(k in mapsum)) { print "W\t" kf[2] " in " kf[1] " is new since the map and names " t; exit }
            inS[k]
          }
          if (kf[2] != "(top)" && !(kf[2] in rname)) { rname[kf[2]]; q[++nq] = kf[2] }
        }
      }
      for (k in inS) { m = split(calls[k], tl, "\n"); for (j = 2; j <= m; j++) print "H\t" tl[j] }
      for (t in rname) print "R\t" t
    }' "$map" sums tests)
}

# _test_pick_trace_since <map sha> <base> <names>: each file outside the scope that changed from the map's
# commit to the base and whose added lines name one of <names> (one a line) or a traced tool (fleet-dispatch,
# agent-queue), one a line. Such a file may call into the scope in a way the trace never saw (a script that
# now runs `agent-queue add`), so the tests that run it are judged by the read (test_pick_trace). A test
# file of the fast tiers and a .bash beside it are left out: their own change since the map already marks
# them (_test_pick_trace_tests' blobs). So is binary media, which no test reads for words; a doc or text
# file stays, as a test that reads one can run what it names (code-review). The paths are named first and
# the diff reads only the rest: in the weights job's blob:none checkout each blob the diff reads is fetched
# (validation; measured on 3 days of main in a blob:none clone: 781 files, 9 MB packed unfiltered, 564 files
# and 6 MB so, about 4 s either way).
_TEST_PICK_TRACE_INERT_RE='\.(png|jpe?g|gif|webp|ico|ttf|otf|woff2?|wav|mp3|ogg|pdf|pb)$'
_test_pick_trace_since() {
  local tools=${_TEST_PICK_TRACE_RE#*\(} list diff paths=()
  tools=${tools%%\)*}
  list=$(git -C "$_TEST_PICK_REPO" -c core.quotePath=false diff --name-only --no-renames "$1" "$2") || return 1
  mapfile -t paths < <(grep -vE -e "$_TEST_PICK_TRACE_RE" -e '^tests/(unit|integ)/.*\.(bats|bash)$' -e "$_TEST_PICK_TRACE_INERT_RE" <<<"$list" | grep . || true)
  [ ${#paths[@]} -gt 0 ] || return 0
  diff=$(git -C "$_TEST_PICK_REPO" --literal-pathspecs -c core.quotePath=false diff -U0 --no-color --no-ext-diff --no-renames "$1" "$2" -- "${paths[@]}") || return 1
  PICK_NAMES=$3$'\n'${tools//|/$'\n'} awk '
    BEGIN { n = split(ENVIRON["PICK_NAMES"], a, "\n"); for (i = 1; i <= n; i++) if (a[i] != "") N[a[i]] }
    /^\+\+\+ / { f = substr($0, 5); f = f ~ /^b\// ? substr(f, 3) : ""; next }
    /^\+/ && f != "" && !(f in out) {
      s = substr($0, 2)
      while (match(s, /[A-Za-z0-9_:.-]+/)) {
        t = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
        if (t in N) { out[f]; print f; break }
      }
    }' <<<"$diff"
}

# test_pick_trace <changed paths> <map>: what the trace map says of the change, for pick.sh. Each
# changed file of the scope span() reads must be changed only inside functions (_test_pick_touched),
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
      *) if ! [[ $l =~ $_TEST_PICK_ENTRY_RE ]] || ! _test_pick_bash_entry "$l"; then continue; fi ;;
    esac
    names=$(_test_pick_touched "$l") || { _TEST_PICK_TRACE_WHY="$l changed outside its functions"; return 0; }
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
  _TEST_PICK_TRACE_NAMED=$(_test_pick_trace_names <<<"$covered" | sort -u | _test_pick_word_re) || true
}
