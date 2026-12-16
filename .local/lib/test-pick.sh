# shellcheck shell=bash
# test-pick.sh - which fast-tier test files a change can affect: tests/pick.sh (the PR gate)
# picks by it, and fleet-bench's hold check reads a merge's "area tests" by it.

# _test_pick_names <changed paths>: the words and parent/name paths test_picked matches, built
# once per change list. A shared basename has an extension and names two or more files outside
# tests/ in the repo this file sits in (README.md, lib.rs); an extensionless one is a command a
# test runs by bare name, so it stays a word even when .local/bin links it from .local/src or a
# stub in tests/helpers shadows it.
_TEST_PICK_REPO="$(git -C "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" rev-parse --show-toplevel 2>/dev/null || echo .)"
# shellcheck source=uncomment.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/uncomment.sh"
_test_pick_names() {
  [ "${_TEST_PICK_NAMES_FOR-}" = "${_TEST_PICK_LIBS-}"$'\x1f'"$1" ] && return 0
  _TEST_PICK_NAMES_FOR="${_TEST_PICK_LIBS-}"$'\x1f'"$1"
  local shared
  shared="$(git -C "$_TEST_PICK_REPO" ls-files 2>/dev/null | grep -v '^tests/' | sed 's#.*/##' | grep -E '.\.' | sort | uniq -d)"
  # The extensionless files under a bin/ directory, the commands, for _test_pick_bare: a data file
  # with no extension (a `canary-lanes` list, a Brewfile) is read by name, so it is never text.
  _TEST_PICK_BARE="$({ grep -E '(^|/)bin/' <<<"$1" || true; } | sed 's#.*/##' | sort -u | { grep -vxFf <(printf '%s\n' "$shared") || true; } | { grep -v '\.' || true; })"
  # The words as one ERE alternation, bounded by anything but a name character: `-` counts as
  # part of the name, so agentctl is not a word of agentctl-run.
  _TEST_PICK_WORDS="$(grep -v '^$' <<<"$1" | sed 's#.*/##' | sort -u | { grep -vxFf <(printf '%s\n' "$shared") || true; } | _test_pick_word_re)"
  # Each of those words with the directory its changed file sits in, `<word><TAB><dir>` (an empty
  # dir at the root), for _test_pick_otherdir.
  _TEST_PICK_PARENTS="$(grep -v '^$' <<<"$1" | awk -F/ 'NR==FNR {s[$0]; next} !($NF in s) {print $NF "\t" (NF > 1 ? $(NF-1) : "")}' \
    <(printf '%s\n' "$shared") - | sort -u)" || true
  _TEST_PICK_PATHS="$(grep -v '^$' <<<"$1" | grep '/' | awk -F/ 'NR==FNR {d[$0]; next} ($NF in d) {print $(NF-1) "/" $NF}' \
    <(printf '%s\n' "$shared") - | sort -u)" || true
  _TEST_PICK_PATHS_RE="$(awk '{gsub(/[][\\.*^$+?(){}|]/, "\\\\&"); o=o (o==""?"":"|") $0} END {printf "%s", o}' <<<"$_TEST_PICK_PATHS")"
  # Every tracked file with one of those basenames: a longer path that names one which did not
  # change is not a use of the one that did (_test_pick_path_named).
  _TEST_PICK_SHARED_FILES="$(git -C "$_TEST_PICK_REPO" ls-files 2>/dev/null |
    awk -F/ 'NR==FNR {sub(/.*\//, ""); b[$0]; next} ($NF in b)' <(printf '%s\n' "$_TEST_PICK_PATHS") -)" || true
  # The fixture entries the change touches (tests/fixtures/<top>/...), as one ERE for a test that
  # names one (`fixtures/<top>`) or seeds its sandbox from one (`sandbox_init <top>`).
  _TEST_PICK_FIXTURES="$(sed -n 's#^tests/fixtures/\([^/]*\).*#\1#p' <<<"$1" | sort -u |
    awk '{gsub(/[][\\.*^$+?(){}|]/, "\\\\&"); o=o (o==""?"":"|") $0}
    END {if (o!="") printf "(fixtures/|sandbox_init[[:space:]]+)(%s)($|[^A-Za-z0-9._-])", o}')" || true
  # The changed paths with a directory in them, as one ERE bounded like a path: the one-level read
  # of a script a test runs (test_picked) matches only these. A lib _test_pick_expand narrowed
  # (_TEST_PICK_LIBS) is matched apart (_TEST_PICK_HOP_LIB, _test_pick_hop_hit).
  _TEST_PICK_HOP="$(grep '/' <<<"$1" | { grep -vxFf <(printf '%s\n' "${_TEST_PICK_LIBS-}") || true; } | _test_pick_word_re .)" || true
  _TEST_PICK_HOP_LIB="$(_test_pick_word_re . <<<"$_TEST_PICK_LIBS")" || true
}
# _test_pick_word_re [.]: the names on stdin, one a line, as one ERE alternation bounded by anything
# but a name character; none prints nothing. With `.` a dot is a name character too, so the
# alternation is bounded like a path.
_test_pick_word_re() {
  awk -v c="A-Za-z0-9${1-}_-" '$0 != "" {gsub(/[][\\.*^$+?(){}|]/, "\\\\&"); o=o (o==""?"":"|") $0}
    END {if (o!="") printf "(^|[^%s])(%s)($|[^%s])", c, o, c}'
}
# _test_pick_aliases: `VAR repo-path` for each `VAR="$REPO_ROOT/<path>"` the shared helpers
# (tests/helpers/*.bash) define, and one ERE for a use of any of those variables, built once.
_test_pick_aliases() {
  [ -n "${_TEST_PICK_ALIASES+x}" ] && return 0
  _TEST_PICK_ALIASES="$(sed -nE 's/^[[:space:]]*(export[[:space:]]+)?([A-Za-z_][A-Za-z0-9_]*)="\$\{?REPO_ROOT\}?\/([^" ]+)".*/\2 \3/p' \
    "$_TEST_PICK_REPO"/tests/helpers/*.bash 2>/dev/null)" || true
  _TEST_PICK_ALIAS_RE="$(awk 'NF {o=o (o==""?"":"|") $1} END {if (o!="") printf "\\$\\{?(%s)([^A-Za-z0-9_]|$)", o}' <<<"$_TEST_PICK_ALIASES")"
}

# _test_pick_depth <changed libs>: 1 when every one of them is sourced by more than _TEST_PICK_HOT
# files, so a change to it is followed to its direct callers only; else 99, no limit. One small lib
# in the change keeps the whole closure (ar-8039).
_test_pick_depth() {
  local l
  while read -r l; do
    [ -z "$l" ] || [ "$(_test_pick_fanout "$l" | grep -c .)" -gt "$_TEST_PICK_HOT" ] || { echo 99; return 0; }
  done <<<"$1"
  echo 1
}

# _test_pick_expand <changed paths>: the list with the scripts that source a changed .sh file (a
# lib, wherever it sits) added, to any depth (a lib that sources a lib), plus each .local/bin link
# to a tool's entry point among them: a test names release-state, not store-auth.sh, so a change to
# .local/lib/store-auth.sh picked none of store_sales, release_state or store_reviews (ar-2508), and
# a change to .local/src/agent-run/lib/role.sh picked no agent_run test (ar-6689). A source line
# is an uncommented `. <path>` or `source <path>` that names the lib (_test_pick_resolve), or
# `. "$VAR"` with VAR assigned its path (_test_pick_sourcers); the result is _TEST_PICK_EXT, built
# once per change list. Limits: it reads the working tree, and a glob is not seen.
# When the picker can read the lib's diff (_test_pick_touched), only a sourcer whose code calls a
# function the diff touched joins _TEST_PICK_EXT; the name of one that does not
# (_TEST_PICK_COND_WORDS) picks a test only when the test calls a touched function itself
# (_test_pick_word_hit). A comment-only change adds none. #4244's one-comment change to
# dotfiles-repos.sh picked 132 unit and 37 integ files, against 23 and 5 without it (plan ar-7120
# P8). Each lib read that way, less one whose own top-level code runs a touched function (every use
# of it reaches the change), is in _TEST_PICK_LIBS, and a script a test runs that names it on a
# source line no longer picks the test by that line (_test_pick_names): the sourcers were decided
# here. A lib outside .local/lib
# and the tool lib folders was not read at all: #4622 moved one comment in
# .config/shared-hooks/project-name.sh, which 39 scripts source by path, and picked 137 unit files
# through those scripts (ar-7619).
_TEST_PICK_LIB_RE='\.sh$'
# A tool's entry point, `.local/src/<tool>/<tool>`: read function by function too when it is a bash script.
_TEST_PICK_ENTRY_RE='^\.local/src/([^/]+)/\1$'
_test_pick_bash_entry() { [ -f "$_TEST_PICK_REPO/$1" ] && head -n 1 "$_TEST_PICK_REPO/$1" | grep -qE '^#!.*(bash|[/ ]sh)([[:space:]]|$)'; }
# More files than this source a lib, and a change to it is followed one file out (see _test_pick_close).
_TEST_PICK_HOT=${_TEST_PICK_HOT:-40} # mechanism: the fan-out past which a full call closure picks most of the tier, set by measuring it
# A line that sources a file: `. <path>` or `source <path>`, after a command separator.
_TEST_PICK_SOURCE_RE='(^|[[:space:];&|({])(\.|source)[[:space:]]'
_test_pick_expand() {
  [ -n "${_TEST_PICK_EXT_FOR+x}" ] && [ "$_TEST_PICK_EXT_FOR" = "${TEST_PICK_BASE-}:$1" ] && return 0
  _TEST_PICK_EXT_FOR="${TEST_PICK_BASE-}:$1" _TEST_PICK_EXT="$1" _TEST_PICK_COND_WORDS="" _TEST_PICK_CALLS="" _TEST_PICK_OWN=""
  _TEST_PICK_LIBS="" _TEST_PICK_VERB_ENT="" _TEST_PICK_VERB_NAMES="" _TEST_PICK_VERB_PARENTS="" _TEST_PICK_VERB_NO="" _TEST_PICK_VERB_GUARD="" _TEST_PICK_VERB_CHG=""
  local pkg l names top="" whole="" funcs="" touched="" deps scope depth close="" reached hit="" miss="" entries="" quiet=""
  pkg="$(_test_pick_pkg_entries "$1")"
  [ -z "$pkg" ] || _TEST_PICK_EXT="$(printf '%s\n%s\n%s\n' "$_TEST_PICK_EXT" "$pkg" "$(_test_pick_links "$pkg")" | grep -v '^$' | sort -u)"
  while read -r l; do
    [ -n "$l" ] || continue
    case $l in *.sh) ;; *) _test_pick_bash_entry "$l" || continue ;; esac
    if ! names="$(_test_pick_touched "$l")"; then whole+=$l$'\n' && continue; fi
    _TEST_PICK_LIBS+=$l$'\n'
    [ -z "$names" ] || funcs+=$l$'\n' touched+=$names$'\n'
    # A tool's entry read function by function is judged by the verbs its dispatcher runs for a
    # touched name (_test_pick_verbs), not by its path, which every test that runs the tool names.
    case $l in *.sh) ;; *) entries+=$l$'\n'; [ -n "$names" ] || quiet+=$l$'\n' ;; esac
  done < <(grep -E "$_TEST_PICK_LIB_RE|$_TEST_PICK_ENTRY_RE" <<<"$1" || true)
  # Only a file a script sources is matched apart (_test_pick_hop_hit): one that nothing outside
  # tests/ sources runs as a command, and a script that runs it by path runs all of it
  # (worktree-remove.sh runs .local/src/tmux/worktree.sh, ar-4309). Limit: a lib that one script
  # sources and another runs by path is judged as sourced.
  _TEST_PICK_LIBS="$(while read -r l; do
    # Not grep -q: it would stop reading, and under pipefail the writer's SIGPIPE fails the pipe.
    [ -n "$l" ] && _test_pick_sourcers "$l" | grep -v '^tests/' >/dev/null && echo "$l"
  done <<<"$_TEST_PICK_LIBS" || true)"
  if [ -n "$touched" ]; then
    # The calls close over the files that can share a process with a touched function: the changed
    # libs, the libs that source one, and every file those source (an entry sources pass.sh and
    # settle.sh, and pass.sh's function calls settle.sh's; fleet-dispatch sources epics.sh, whose
    # code calls reconcile.sh's epic_verify_task).
    deps="$(_test_pick_fanout "$funcs")"
    scope="$(printf '%s\n%s\n%s\n' "$funcs" "$deps" "$(_test_pick_sourced "$funcs$deps")" | grep -v '^$' | sort -u)"
    depth="$(_test_pick_depth "$funcs")"
    close="$(_test_pick_close "$touched" "$scope" "$funcs" "$depth")"
    _TEST_PICK_CALLS="$(sed -n 's/^N //p' <<<"$close")"
    # A file whose top-level code calls a touched function runs it for every script that sources it.
    top="$(sed -n 's/^F //p' <<<"$close")"
    [ -z "$top" ] || _TEST_PICK_LIBS="$(grep -vxFf <(printf '%s\n' "$top") <<<"$_TEST_PICK_LIBS" || true)"
    [ -z "$top" ] || hit="$(printf '%s\n%s\n' "$top" "$(_test_pick_fanout "$top")" | grep -xFf <(printf '%s\n' "$deps") || true)"
    # Every file whose code reaches a touched function it can see (the closure's R lines) is a
    # changed file; the sourcers that do not are the conditional names below.
    reached="$(sed -n 's/^R //p' <<<"$close")"
    hit+=$'\n'"$reached"
    # Followed to direct callers only, a tool's own lib that calls one picks the tool's own tests
    # (tests/<tier>/<tool>/, `-` as `_`), not every test that runs the tool as a dependency.
    [ "$depth" -gt 1 ] || _TEST_PICK_OWN="$(sed -nE 's#^\.local/src/([^/]+)/lib/.*#\1#p' <<<"$reached" | tr - _ | sort -u)"
    miss="$(grep -vxFf <(printf '%s\n' "$hit") <<<"$deps" || true)"
  fi
  [ -z "$whole" ] || hit+=$'\n'"$(_test_pick_fanout "$whole")"
  _TEST_PICK_EXT="$(printf '%s\n%s\n%s\n' "$_TEST_PICK_EXT" "$hit" "$(_test_pick_links "$hit")" | grep -v '^$' | sort -u)"
  _test_pick_verbs "$close" "$entries" "$quiet"
  [ -n "$miss" ] || return 0
  # The sourcers that call none: their names pick a test only when it calls a touched function itself.
  _TEST_PICK_COND_WORDS="$(printf '%s\n%s\n' "$miss" "$(_test_pick_links "$miss")" | grep -v '^$' |
    { grep -vxFf <(printf '%s\n' "$_TEST_PICK_EXT") || true; } | sed 's#.*/##' | sort -u | _test_pick_word_re)" || true
}

# _test_pick_verbs <close output> <changed entries read by function> <those with no touched function>:
# the entries a test runs by verb. A dispatcher is a `case "${1:-}" in` in main or at the top of a
# file, each arm a key of the closure of its own: a touched name an arm reaches is a V line, and
# every plain label of a dispatcher an A line. An entry that sources such a file and calls its main,
# or holds the dispatcher, is run for a touched name only by the verbs V names; _TEST_PICK_VERB_NO
# lists the other verbs (`<entry> <verb>`), and _test_pick_verb_hit takes a test that runs the entry
# by one of them as not run. A changed entry whose touched function no arm, top-level line or other
# function reaches stays a changed path (its tests all run); one with no touched function (a comment,
# a trailing comment) is run by no verb, and only a test that reads its text is picked. Sets
# _TEST_PICK_VERB_ENT (the entry basenames as one alternation), _TEST_PICK_VERB_NAMES (one a line, which
# _test_pick_bare reads as commands), _TEST_PICK_VERB_PARENTS (`<name><TAB><dir>` for _test_pick_otherdir),
# _TEST_PICK_VERB_CHG (the changed ones, space-padded) and _TEST_PICK_VERB_GUARD (every one is safe to
# source: a test that sources it runs no verb). Why: a change to the one verb `record` of fleet-dispatch
# picked every test that names the entry, 99 of 112 fleet_dispatch files (ar-8506).
_test_pick_verbs() {
  local close=$1 vfiles afiles all e f base ents="" chg="" guard=1 va aa no="" par="" tab=$'\t'
  vfiles="$(sed -n "s/^V \(.*\)$tab.*/\1/p" <<<"$close" | sort -u)"
  afiles="$(sed -n "s/^A \(.*\)$tab.*/\1/p" <<<"$close" | sort -u)"
  # A changed entry is narrowed when its change is only comment, or when only the closure's V lines reach it.
  local top reached
  top="$(sed -n 's/^F //p' <<<"$close")" reached="$(sed -n 's/^R //p' <<<"$close")"
  while read -r e; do
    [ -n "$e" ] || continue
    if grep -qxF "$e" <<<"$3"; then chg+=$e$'\n'
    elif grep -qxF "$e" <<<"$vfiles" && ! grep -qxF "$e" <<<"$top"$'\n'"$reached"; then chg+=$e$'\n'
    else _TEST_PICK_EXT="$(printf '%s\n%s\n' "$_TEST_PICK_EXT" "$e" | grep -v '^$' | sort -u)"; fi
  done <<<"$2"
  # Narrowed: not a changed path any more, and not a name that picks every test that holds it.
  [ -z "$chg" ] || _TEST_PICK_EXT="$(grep -vxFf <(printf '%s\n' "$chg") <<<"$_TEST_PICK_EXT" || true)"
  [ -n "$vfiles$chg" ] || return 0
  all="$(printf '%s\n%s\n%s\n' "$vfiles" "$(_test_pick_fanout "$vfiles")" "$chg" | grep -v '^$' | sort -u)"
  all="$(printf '%s\n%s\n' "$all" "$(_test_pick_links "$all")" | grep -v '^$' | sort -u)"
  while read -r e; do
    base=${e##*/}
    case $base in *.*) continue ;; esac
    [ -f "$_TEST_PICK_REPO/$e" ] || continue
    grep -qxF "$e" <<<"$_TEST_PICK_EXT" && continue
    grep -qxF "$base" < <(sed 's#.*/##' <<<"$_TEST_PICK_EXT") && continue
    if ! grep -qxF "$e" <<<"$vfiles"$'\n'"$chg"; then
      grep -qE '(^|[;&|({[:space:]])main[[:space:]]+"\$@"' "$_TEST_PICK_REPO/$e" || continue
    fi
    # The verbs of every dispatcher the entry shares a process with that none of the touched names reach.
    # A verb is run when ANY dispatcher of the entry reaches a touched name by it: the entry's own tail
    # `case` (run | kick | record) and main's in core.sh both answer `record`.
    va="" aa=""
    while read -r f; do
      [ "$f" = "$e" ] || grep -qxF "$e" <<<"$(_test_pick_fanout "$f")" || continue
      va+="$(sed -n "s#^V $f$tab##p" <<<"$close")"$'\n'
      aa+="$(sed -n "s#^A $f$tab##p" <<<"$close")"$'\n'
    done <<<"$afiles"
    if grep -qxF "$e" <<<"$3" && ! grep -q . <<<"$va"; then no+="$base *"$'\n'
    else no+="$(grep -v '^$' <<<"$aa" | { grep -vxFf <(printf '%s\n' "$va") || true; } | sed "s#^#$base #" || true)"$'\n'
    fi
    ents+=$base$'\n'
    grep -qxF "$e" <<<"$chg" && _TEST_PICK_VERB_CHG+=" $base"
    grep -qF 'BASH_SOURCE[0]}" = "$0"' "$_TEST_PICK_REPO/$e" || guard=
    par+="$(printf '%s\t%s' "$base" "$(basename "$(dirname "$e")")")"$'\n'
  done <<<"$all"
  ents="$(grep -v '^$' <<<"$ents" | sort -u)" || true
  [ -n "$ents" ] || return 0
  _TEST_PICK_VERB_CHG+=" "
  _TEST_PICK_VERB_NO="$(grep -v '^$' <<<"$no" | sort -u || true)"
  _TEST_PICK_VERB_ENT="$(sed 's/[][\\.*^$+?(){}|]/\\&/g' <<<"$ents" | paste -sd'|')"
  _TEST_PICK_VERB_NAMES=$ents
  _TEST_PICK_VERB_PARENTS="$(grep -v '^$' <<<"$par" | sort -u || true)"
  _TEST_PICK_VERB_GUARD=$guard
}

# _test_pick_fanout <libs>: every tracked file that sources one of <libs>, to any depth, one a line.
_test_pick_fanout() {
  local new seen="" libs out=""
  new="$(grep -v '^$' <<<"$1" | sort -u)" || true
  while [ -n "$new" ]; do
    seen+="$new"$'\n'
    libs="$(_test_pick_sourcers "$new")"
    out+=$libs$'\n'
    # The next round: dependents that are libs themselves and were not looked up yet.
    new="$(grep -E "$_TEST_PICK_LIB_RE" <<<"$libs" | { grep -vxFf <(printf '%s' "$seen") || true; })" || true
  done
  grep -v '^$' <<<"$out" | sort -u || true
}

# A source line names a file by a path, and many libs share a basename (settle.sh, core.sh and
# item.sh are each in two or more tool folders), so the name alone is not the file. tail(<line>,
# <at>, <length>) is the literal path the line gives for the name at <at>: the run of path
# characters before it, less a leading variable (`$SPLIT_DIR/`, `${D}/`), a leading `/` or `./`,
# and everything up to a `../`. _test_pick_resolve maps it to the tracked files it can be.
_TEST_PICK_TAIL_AWK='
  function tail(u, k, len,   s, t, p) {
    s = k; while (s > 1 && substr(u, s - 1, 1) ~ /[A-Za-z0-9_.\/-]/) s--
    t = substr(u, s, k + len - s); p = s > 1 ? substr(u, s - 1, 1) : ""
    if ((p == "$" || p == "{") && !sub(/^[^\/]*\//, "", t)) t = substr(u, k, len)
    sub(/^.*\.\.\//, "", t); sub(/^\/+/, "", t); while (sub(/^\.\//, "", t)) {}
    return t
  }
'

# _test_pick_resolve: `<sourcer><TAB><tail>` lines on stdin to `<sourcer><TAB><file>`, each tracked
# .sh file the tail can name: the ones whose path ends in the tail (every one of its basename when
# none does), narrowed to the ones in the sourcer's own tree when any is there, its tool folder
# (.local/src/<tool>/) or else its directory. agent-queue's `. "$SPLIT_DIR/lib/settle.sh"` is its
# own lib/settle.sh, not fleet-dispatch's: read by basename, a one-function change to fleet-dispatch's
# settle.sh pulled agent-queue and the 30 libs it sources into the call closure, and #4622 picked 173
# of 338 unit files (ar-7619). A tail that names files outside the sourcer's tree keeps them all.
_test_pick_resolve() {
  awk -F'\t' '
    function tree(f,   t) {
      if (match(f, /^\.local\/src\/[^\/]+\//)) return substr(f, 1, RLENGTH)
      t = f; return sub(/\/[^\/]*$/, "/", t) ? t : ""
    }
    NR == FNR { b = $0; sub(/.*\//, "", b); by[b] = by[b] "\n" $0; next }
    {
      b = $2; sub(/.*\//, "", b); if (!(b in by)) next
      n = split(substr(by[b], 2), c, "\n"); m = 0
      for (i = 1; i <= n; i++) if (c[i] == $2 || substr(c[i], length(c[i]) - length($2)) == "/" $2) keep[++m] = c[i]
      if (!m) for (i = 1; i <= n; i++) keep[++m] = c[i]
      own = tree($1); o = 0
      if (own != "") for (i = 1; i <= m; i++) if (index(keep[i], own) == 1) o++
      for (i = 1; i <= m; i++) if (!o || index(keep[i], own) == 1) print $1 "\t" keep[i]
    }' <(git -C "$_TEST_PICK_REPO" ls-files -- '*.sh' 2>/dev/null) - | sort -u
}

# _test_pick_sourced <files>: the tracked .sh files an uncommented source line of one of <files>
# names (_test_pick_resolve), and the ones those name, to any depth (a function of a file two
# sources away still shares the process). Limit: a file sourced through a variable name or a glob
# is not seen.
_test_pick_sourced() {
  local new=$1 seen="" out=""
  while [ -n "$new" ]; do
    seen+=$new$'\n'
    new="$(_test_pick_edges "$new" | cut -f2)" || true
    [ -n "$new" ] || break
    out+=$new$'\n'
    new="$(grep -v '^$' <<<"$new" | sort -u | { grep -vxFf <(printf '%s' "$seen") || true; })" || true
  done
  grep -v '^$' <<<"$out" | sort -u || true
}

# _test_pick_edges <files>: `<file><TAB><sourced file>` for each tracked .sh file an uncommented source
# line of <file> names (_test_pick_resolve), one level.
_test_pick_edges() {
  local f
  while read -r f; do
    [ -f "$_TEST_PICK_REPO/$f" ] || continue
    uncomment <"$_TEST_PICK_REPO/$f" | grep -E "$_TEST_PICK_SOURCE_RE" |
      PICK_F=$f awk "$_TEST_PICK_TAIL_AWK"'{
        u = " " $0 " "; off = 0
        while (match(substr(u, off + 1), /[A-Za-z0-9_.-]+\.sh/)) {
          k = off + RSTART; off = k + RLENGTH - 1
          if (substr(u, off + 1, 1) !~ /[A-Za-z0-9_.-]/) print ENVIRON["PICK_F"] "\t" tail(u, k, RLENGTH)
        } }' || true
  done <<<"$1" | _test_pick_resolve
}

# _test_pick_sourcers <lib paths, one a line>: the tracked files with an uncommented `. <path>` or
# `source <path>` line that names one of them (_test_pick_resolve), its basename bounded by a
# non-name character on both sides, or with an assignment that names one, `VAR="${VAR:-<path>}"`,
# and a source line of a variable, `. "$VAR"`: mkt and project-timeline source project-name.sh
# that way, event-catalogue through a second variable, and a test hands them the lib through VAR
# (_test_pick_unpoint).
_test_pick_sourcers() {
  local -a args=()
  local f
  while read -r f; do [ -n "$f" ] && args+=(-e "${f##*/}"); done <<<"$1"
  [ "${#args[@]}" -gt 0 ] || return 0
  {
    # `V <file>` for each file that sources the value of a variable, first, for the join below.
    git -C "$_TEST_PICK_REPO" grep -nIE '(\.|source)[[:space:]]+"?\$' 2>/dev/null | awk -F: '
      { t = substr($0, length($1) + length($2) + 3)
        if (t !~ /^[[:space:]]*#/ && t ~ /(^|[[:space:];&|({])(\.|source)[[:space:]]+"?\$\{?[A-Za-z_]/) print "V\t" $1 }'
    git -C "$_TEST_PICK_REPO" grep -nIF "${args[@]}" 2>/dev/null |
      PICK_SOURCE_RE=$_TEST_PICK_SOURCE_RE awk -F: -v names="$(sed 's#.*/##' <<<"$1" | sort -u | tr '\n' '|')" "$_TEST_PICK_TAIL_AWK"'
        BEGIN { n = split(names, nm, "|") }
        { f = $1; t = substr($0, length($1 ) + length($2) + 3); v = ""
          if (t ~ /^[[:space:]]*#/) next
          if (t !~ ENVIRON["PICK_SOURCE_RE"]) {
            if (!match(t, /^[[:space:]]*((export|local|readonly|declare)[[:space:]]+(-[A-Za-z]+[[:space:]]+)?)?[A-Za-z_][A-Za-z0-9_]*=/)) next
            v = substr(t, RSTART, RLENGTH - 1); sub(/.*[[:space:]]/, "", v)
          }
          for (i = 1; i <= n; i++) {
            if (nm[i] == "") continue
            # Every occurrence, bounded by a non-name character on both sides (the line is padded).
            u = " " t " "; off = 0
            while ((j = index(substr(u, off + 1), nm[i])) > 0) {
              k = off + j
              if (substr(u, k - 1, 1) !~ /[A-Za-z0-9_.-]/ && substr(u, k + length(nm[i]), 1) !~ /[A-Za-z0-9_.-]/) print (v == "" ? "S" : "A") "\t" f "\t" tail(u, k, length(nm[i])) "\t" v
              off = k
            }
          } }'
  } | awk -F'\t' '$1 == "V" { src[$2]; next } $1 == "S" || $2 in src { print $2 "\t" $3 }' |
    _test_pick_resolve | awk -F'\t' 'NR == FNR { want[$0]; next } $2 in want { print $1 }' <(printf '%s\n' "$1") - | sort -u
}

# The awk both readers below share: span(<file>, <line>, <text>) reads one line of a shell file into
# its function spans. sid[file, line] is the span the line sits in, fname[span] the names defined
# there (a nested definition's name joins its outer one's), and bad[file] marks a file it cannot
# read that way: a column-0 definition inside an open one (a body closed by an indented brace), or
# a definition, a heredoc or a quote left open at the end (finish()), two heredocs opened on one
# line. lex() carries the open quotes across lines, so H[file, line] marks a line that starts in a
# heredoc's body or inside a quote, where a `#` or blank line is data and no definition starts; a
# `<<` inside `((` is a shift, not a heredoc.
# A definition starts at column 0; one indented outside a function (inside an `if`) is top-level code.
_TEST_PICK_SPAN_AWK='
  function hdr(s,   m) {
    hrest = ""
    if (!match(s, /^[[:space:]]*(function[[:space:]]+)?[A-Za-z_][A-Za-z0-9_:.-]*[[:space:]]*\(\)/))
      if (!match(s, /^[[:space:]]*function[[:space:]]+[A-Za-z_][A-Za-z0-9_:.-]*/)) return ""
    m = substr(s, RSTART, RLENGTH); hrest = substr(s, RSTART + RLENGTH)
    if (hrest !~ /^[[:space:]]*([{(]|$)/) return ""
    sub(/^[[:space:]]*(function[[:space:]]+)?/, "", m); sub(/[[:space:]]*\(\)$/, "", m)
    return m
  }
  # lex(f, s): the quote stack qs[f] after the line, one character a level: the quote, "a" for an
  # ANSI-C $-quote, "(" for $( ). A `#` after a blank in code ends the line; a `<<word` in code
  # opens a heredoc.
  function lex(f, s,   q, i, n, c, t, w) {
    q = qs[f]; n = length(s)
    for (i = 1; i <= n; i++) {
      c = substr(s, i, 1); t = substr(q, length(q))
      if (t == "\047") { if (c == "\047") q = substr(q, 1, length(q) - 1); continue }
      if (c == "\\") { i++; continue }
      if (t == "a") { if (c == "\047") q = substr(q, 1, length(q) - 1); continue }
      if (c == "$" && substr(s, i + 1, 1) == "(") { q = q "("; i++; continue }
      if (t == "\"") { if (c == "\"") q = substr(q, 1, length(q) - 1); continue }
      if (c == "\"") q = q c
      else if (c == "\047") q = q (substr(s, i - 1, 1) == "$" ? "a" : c)
      else if (t == "(" && c == "(") q = q c
      else if (t == "(" && c == ")") q = substr(q, 1, length(q) - 1)
      else if (c == "#" && (i == 1 || substr(s, i - 1, 1) ~ /[[:space:];&|(]/)) break
      else if (c == "<" && substr(s, i - 1, 1) != "<" && s !~ /\(\(/ &&
        match(substr(s, i), /^<<-?[[:space:]]*["\047\\]?[A-Za-z_][A-Za-z0-9_]*["\047]?/)) {
        if (hw[f] != "") bad[f] = 1
        w = substr(s, i + 2, RLENGTH - 2); i += RLENGTH - 1; hs[f] = w ~ /^-/
        sub(/^-?[[:space:]]*["\047\\]?/, "", w); sub(/["\047]$/, "", w); hw[f] = w
      }
    }
    qs[f] = q
  }
  function span(f, n, s,   h, r, w, q) {
    if (hw[f] != "") {
      H[f, n] = 1; w = s; if (hs[f]) sub(/^\t+/, "", w)
      if (w == hw[f]) hw[f] = ""
      if (cur[f]) sid[f, n] = cur[f]
      return
    }
    q = qs[f]; lex(f, s)
    if (q != "") {
      if (substr(q, length(q)) != "(") H[f, n] = 1
      if (cur[f]) sid[f, n] = cur[f]
      return
    }
    h = hdr(s)
    if (cur[f]) {
      if (h != "" && s !~ /^[[:space:]]/) bad[f] = 1
      else if (h != "") fname[cur[f]] = fname[cur[f]] " " h
      sid[f, n] = cur[f]
      if (s ~ /^[})]/) cur[f] = 0
      return
    }
    if (h == "" || s ~ /^[[:space:]]/) return
    fname[++ids] = h; ffile[ids] = f; sid[f, n] = ids
    r = hrest; sub(/[[:space:]]+#.*$/, "", r)
    cur[f] = r ~ /^[[:space:]]*[{(].*[})][[:space:]]*;?[[:space:]]*$/ ? 0 : ids
  }
  function finish(   f) {
    for (f in cur) if (cur[f]) bad[f] = 1
    for (f in hw) if (hw[f] != "") bad[f] = 1
    for (f in qs) if (qs[f] != "") bad[f] = 1
  }
'

# _test_pick_touched <lib>: the functions the change from $TEST_PICK_BASE to HEAD touches in <lib>,
# one a line, none when every changed line is a comment or blank, or one whose lines differ only in
# their trailing comments from the lines they replace (ar-8506: ae1b7e915 reworded the comment of one
# default in the fleet-dispatch entry, which picked 178 unit files). Status 1, the whole lib, when a
# changed line is top-level code (an assignment, a default, a source line), when the diff cannot be
# read (no base: fleet-bench's hold check; a lib added, deleted or emptied; a path the base..HEAD
# diff does not cover, as a PICK_CHANGED list), or when span() cannot read either side.
_test_pick_touched() {
  local base=${TEST_PICK_BASE-} old new diff
  [ -n "$base" ] || return 1
  old="$(git -C "$_TEST_PICK_REPO" show "$base:$1" 2>/dev/null)" && [ -n "$old" ] || return 1
  new="$(git -C "$_TEST_PICK_REPO" show "HEAD:$1" 2>/dev/null)" && [ -n "$new" ] || return 1
  diff="$(git -C "$_TEST_PICK_REPO" diff -U0 --no-color --no-ext-diff "$base" HEAD -- "$1" 2>/dev/null)" && [ -n "$diff" ] || return 1
  awk "$_TEST_PICK_SPAN_AWK"'
    function mark(f, l,   k, nm, i) {
      if (bad[f] || !((f, l) in sid)) { top = 1; return }
      k = split(fname[sid[f, l]], nm, " "); for (i = 1; i <= k; i++) out[nm[i]]
    }
    # A line without its trailing comment, when the text before the ` #` has no open quote or backslash.
    function ntc(s,   p) {
      if (!match(s, /[[:space:]]#/)) return s
      p = substr(s, 1, RSTART - 1)
      if (p ~ /\\/ || gsub(/"/, "&", p) % 2 || gsub(/\047/, "&", p) % 2) return s
      return p
    }
    # The code lines of a hunk are the touched ones unless the lines taken out and the lines put in
    # differ only in their trailing comments.
    function flush(   i, same) {
      same = (nm == np)
      for (i = 1; same && i <= nm; i++) if (ntc(ml[i]) != ntc(pl[i]) || (1, mo[i]) in H || (2, pn[i]) in H) same = 0
      if (!same) { for (i = 1; i <= nm; i++) mark(1, mo[i]); for (i = 1; i <= np; i++) mark(2, pn[i]) }
      nm = np = 0
    }
    FNR == 1 && ++side == 3 { finish() }
    side < 3 { span(side, FNR, $0); next }
    /^@@ / { flush(); split(substr($2, 2), a, ","); o = a[1]; split(substr($3, 2), a, ","); n = a[1]; hunk = 1; next }
    !hunk { next }
    /^-/ { if (substr($0, 2) !~ /^[[:space:]]*(#|$)/ || (1, o) in H) { ml[++nm] = substr($0, 2); mo[nm] = o }; o++; next }
    /^\+/ { if (substr($0, 2) !~ /^[[:space:]]*(#|$)/ || (2, n) in H) { pl[++np] = substr($0, 2); pn[np] = n }; n++ }
    END { flush(); if (top) exit 1; for (k in out) print k }' <(printf '%s\n' "$old") <(printf '%s\n' "$new") <(printf '%s\n' "$diff")
}

# The awk the call readers share. scan(<text>, <calls>, <built>) adds each word of the text that can
# call a function to <calls>: a run of name characters not after a `/` or `$` (a path, a variable)
# and not before a `/` or `=` (a path, an assignment), or the word of a `${name:-word}`; a word just
# before a `$` also goes in <built>, a name built at run time (`"cmd_$v"`). prefixes(<name>, <arr>)
# adds each prefix of the name that ends in `_` or `-` after a letter, so a touched cmd_effect is
# called by `"cmd_$v"`.
_TEST_PICK_TOK_AWK='
  function scan(s, calls, built,   t, b, p, a) {
    while (match(s, /[A-Za-z0-9_:.-]+/)) {
      t = substr(s, RSTART, RLENGTH); b = RSTART > 1 ? substr(s, RSTART - 1, 1) : ""
      p = RSTART > 2 ? substr(s, RSTART - 2, 1) : ""
      a = substr(s, RSTART + RLENGTH, 1); s = substr(s, RSTART + RLENGTH)
      # ${name:-word} and its kin: the word after the operator is a name the expansion can run.
      if (b == "{" && p == "$") { if (!match(t, /^[A-Za-z0-9_]+:?[-=+?]/)) continue; t = substr(t, RLENGTH + 1) }
      if (b == "/" || b == "$" || t !~ /^[A-Za-z_]/) continue
      if (a != "/" && a != "=") calls[t] = 1
      if (a == "$") built[t] = 1
    }
  }
  function prefixes(n, arr,   i, c, p) {
    for (i = 3; i < length(n); i++) {
      c = substr(n, i, 1); p = substr(n, 1, i)
      if ((c == "_" || c == "-") && p ~ /[A-Za-z]/) arr[p] = 1
    }
  }
'

# _test_pick_calls: status 0 when the text on stdin calls a function of _TEST_PICK_CALLS (one a line).
_test_pick_calls() {
  [ -n "$_TEST_PICK_CALLS" ] || return 1
  PICK_CALLS=$_TEST_PICK_CALLS awk "$_TEST_PICK_TOK_AWK"'
    BEGIN { k = split(ENVIRON["PICK_CALLS"], a, "\n"); for (i = 1; i <= k; i++) if (a[i] != "") { T[a[i]]; prefixes(a[i], P) } }
    { split("", c); split("", b); scan($0, c, b)
      for (t in c) if (t in T) { hit = 1; exit }
      for (t in b) if (t in P) { hit = 1; exit } }
    END { exit !hit }'
}

_TEST_PICK_CLOSE_AWK='
    # nocomment(s): the line without a trailing comment: a `#` after a blank or separator outside
    # quotes. A word in one is prose (`. session-outcomes.sh   # forge_canonical, so_forgejo_*`).
    function nocomment(s,   i, n, c, q) {
      n = length(s); q = ""
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (c == "\\") { i++; continue }
        if (q != "") { if (c == q) q = ""; continue }
        if (c == "\"" || c == "\047") q = c
        else if (c == "#" && (i == 1 || substr(s, i - 1, 1) ~ /[[:space:];&|(]/)) return substr(s, 1, i - 1)
      }
      return s
    }
    # runs(s): whether a line can run the text of its quotes: a `$(`, a backtick, trap, eval or a `-c`.
    function runs(s) { return s ~ /\$\(|`/ || execs(s) }
    # execs(s): the line hands a string to a shell to run (trap, eval, `-c`), so its quotes are code.
    # A `-c` counts after a shell, flock, su or script word only: `jq -c`, `stat -c` and `wc -c` run none;
    # a line led by a `-c` that opens a quote continues a command it cannot see, so it counts too.
    function execs(s) { return s ~ /(^|[[:space:];&|(])(trap|eval)[[:space:]]/ || s ~ /(^|[^A-Za-z0-9_.-])((ba|z|da|k)?sh|flock|su|script)[[:space:]][^|;&]*-[A-Za-z]*c([[:space:]]|$)/ || s ~ /^[[:space:]]*-[A-Za-z]*c[[:space:]]+["\047]/ }
    # code(s): the line with the words that call nothing blanked (ar-9354). Those are: a word in a quote
    # that holds a blank (an open one to the end of the line), which is data (an assignment, an echo,
    # a jq program); a name a declaration or read lists; and an argument of a command whose name holds
    # a `-`, as no function here does, so it is another process (`agent-queue gate`). A quote of one
    # word stays, as a callback name or a built one ("cmd_$verb") is; a `$(`, `<(` or `>(` starts a
    # command of its own, in a quote too. A line with a backtick, trap, eval or -c is left whole.
    function code(s,   n, i, c, o, q, qd, cp, md, iv, sp, Q, QB, M, P, pd, r, j, w, a) {
      if (s ~ /`/ || execs(s)) return s
      n = length(s); o = ""; q = ""; cp = 1; md = 0; iv = 0; sp = 0; pd = 0
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q == "\047") { if (c == q) q = ""; o = o ((qd || md == 2) && c != q && c ~ /[A-Za-z0-9_]/ ? " " : c); continue }
        if (c == "\\") { o = o substr(s, i, 2); i++; continue }
        if (q != "" && c == q) { q = ""; o = o c; continue }
        if (q == "" && (c == "\"" || c == "\047")) {
          r = substr(s, i + 1); for (j = 1; j <= length(r); j++) { a = substr(r, j, 1); if (a == "\\" && c == "\"") j++; else if (a == c || c == "\"" && substr(r, j, 2) == "$(") break }
          q = c; qd = substr(r, 1, j - 1) ~ /[[:space:]]/; if (cp && !iv) { cp = 0; md = 0 }; o = o c; continue
        }
        if ((c == "$" || q == "" && (c == "<" || c == ">")) && substr(s, i + 1, 1) == "(" && substr(s, i + 2, 1) != "(") {
          sp++; Q[sp] = q; QB[sp] = qd; M[sp] = md; P[sp] = pd; q = ""; md = 0; cp = 1; iv = 0; pd = 0; o = o c "("; i++; continue
        }
        if (c == "$" && match(substr(s, i + 1), /^(\{[^}]*\}|[A-Za-z0-9_@*#?!-]+)/)) {
          w = substr(s, i, RLENGTH + 1); o = o (md == 2 || q != "" && qd ? "" : w); i += RLENGTH; if (cp && q == "" && !iv) { cp = 0; md = 0 }; continue
        }
        if (match(substr(s, i), /^[A-Za-z0-9_:.-]+/)) {
          w = substr(s, i, RLENGTH); a = substr(s, i + RLENGTH, 1); i += RLENGTH - 1
          if (q != "") { o = o (qd || md == 2 ? "" : w); continue }
          if (iv) { o = o w; continue }
          if (cp && (a == "=" || a == "+" && substr(s, i + 2, 1) == "=") && w ~ /^[A-Za-z_][A-Za-z0-9_]*$/) { o = o w; iv = 1; continue }
          if (cp) {
            o = o w
            if (w ~ /^(if|then|do|else|elif|while|until|time)$/) continue
            cp = 0; md = w ~ /^(local|declare|typeset|readonly|export|unset|read)$/ ? 1 : w ~ /^[A-Za-z][A-Za-z0-9_.]*-[A-Za-z0-9_.-]*$/ ? 2 : 0
            continue
          }
          o = o (md == 2 || md == 1 && a != "=" && w ~ /^[A-Za-z_][A-Za-z0-9_]*$/ ? "" : w); continue
        }
        if (q == "") {
          if (c ~ /[[:space:]]/) iv = 0
          else if (c ~ /[;&|{}]/) { cp = 1; md = 0; iv = 0 }
          else if (c == "(") { pd++; cp = 1; md = 0; iv = 0 }
          else if (c == ")") {
            if (pd) { pd--; md = 0 }
            else if (sp) { q = Q[sp]; qd = QB[sp]; md = M[sp]; pd = P[sp]; sp--; iv = 0 }
            cp = 0
          }
        }
        o = o c
      }
      return o
    }
    function index_line(k, s, data,   c, b, t) {
      if (!data) s = code(nocomment(s))
      split("", c); split("", b); scan(s, c, b)
      for (t in c) if (!((t, k) in seen)) { seen[t, k]; idx[t] = idx[t] SUBSEP k }
      for (t in b) if (!((t, "$", k) in seen)) { seen[t, "$", k]; pidx[t] = pidx[t] SUBSEP k }
    }
    # A name queues once per file that defines it ("" for the touched names of the changed libs,
    # which every file sees).
    function add(n, sc, d,   q) { q = n SUBSEP sc; if (!(q in T)) { T[q]; QN[++qn] = n; QS[qn] = sc; QD[qn] = d; if (d > maxq) maxq = d } }
    function names(id, d,   m, nm) { m = split(fname[id], nm, " "); while (m) add(nm[m--], ffile[id], d) }
    # sees(f, g): whether file g shares a process with f: g is in what some file that is f or sources
    # f, to any depth, sources, to any depth. Read once per f.
    function sees(f, g,   st, sp, x, m, ks, i, r, up) {
      if (!(f in walked)) {
        walked[f]; up[f]; st[1] = f; sp = 1
        while (sp) {
          x = st[sp--]; m = split(rev[x], ks, SUBSEP)
          for (i = 2; i <= m; i++) if (!(ks[i] in up)) { up[ks[i]]; st[++sp] = ks[i] }
        }
        for (r in up) {
          if ((f, r) in vis) continue
          vis[f, r]; st[1] = r; sp = 1
          while (sp) {
            x = st[sp--]; m = split(fwd[x], ks, SUBSEP)
            for (i = 2; i <= m; i++) if (!((f, ks[i]) in vis)) { vis[f, ks[i]]; st[++sp] = ks[i] }
          }
        }
      }
      return (f, g) in vis
    }
    # A body that calls a touched name: its file is reached and its names are touched; a top-level
    # one marks its file, and in a file span() cannot read, either marks the file and touches every
    # name it defines.
    function hitkey(k, sc, d,   f, i, t) {
      t = substr(k, 1, 1) == "T"; f = t ? substr(k, 2) : ffile[k]
      if (sc != "" && !sees(sc, f)) return
      if (sc == "" ? !(f in chg) : sc != f) d++
      if (d > maxd) return
      if (k in done) return
      if ((k in armlab) && !bad[f]) { done[k]; vhit[k]; if (f ~ /\.[A-Za-z0-9]+$/) reach[f]; return }
      done[k]; reach[f]; if (t || bad[f]) top[f]
      if (!bad[f]) { if (!t) names(k, d); return }
      if (f in donef) return
      donef[f]; for (i = 1; i <= ids; i++) if (ffile[i] == f) names(i, d)
    }
    function hitlist(l, sc, d,   m, ks, j) { m = split(l, ks, SUBSEP); for (j = 2; j <= m; j++) hitkey(ks[j], sc, d) }
    # Verb dispatchers. A `case "${1:-}" in` in a function named main, or in the top-level code of a
    # file, gives each arm body a key of its own (armlab[key]: the verbs it runs for, a label that is
    # no plain word as `*`), so a touched name in an arm reaches those verbs (V lines) and not the
    # whole function or file. Every plain label of a dispatcher is an A line. A body is cut at its
    # `;;` outside quotes and inner cases; one this cannot read to the end marks the file unreadable
    # (bad), which is the whole-file reach as before. ds[f]: 0 outside, 1 between arms, 2 in an arm.
    # A data line led by `#` is a comment of the program it holds (jq, awk, a heredoc), so its words
    # call nothing unless it runs a `$(` or backtick (ar-9354: jq comments in the fleet-dispatch
    # entry naming gate and picks marked its top level and picked every fleet-dispatch test).
    function feed(f, key, s, data,   rest, rs, rl, lab, k, a, i, c, q, p, w, n, stop) {
      if (data) {
        if (s ~ /^[[:space:]]*#/ && s !~ /\$\(|`/) return
        k = ds[f] == 2 ? dk[f] : key
        # A line inside a single quote is data up to its closing quote (a jq or awk program), unless the
        # line that opened the quote hands it to a shell; what follows is code again under a `$(`.
        q = substr(pq[f], length(pq[f]))
        if (ph[f] == "" && !ex[f] && (q == "\047" || q == "a")) {
          n = length(s)
          for (i = 1; i <= n; i++) { c = substr(s, i, 1); if (c == "\\" && q == "a") i++; else if (c == "\047") break }
          if (i > n) return
          rest = substr(pq[f], 1, length(pq[f]) - 1); rest = substr(rest, length(rest))
          w = substr(s, i + 1); tl[f] = !runs(w); ex[f] = execs(w)
          index_line(k, w, rest != "" && rest != "("); return
        }
        if (ph[f] != "" || !tl[f] || runs(s)) { index_line(k, s, 1); return }
        # The body of a quote a line opened as data: only the code after its closing quote is read.
        if (qs[f] != "") return
        q = pq[f]
        if (q != "\"" && q != "\047") { index_line(k, s, 1); return }
        n = length(s)
        for (i = 1; i <= n; i++) { c = substr(s, i, 1); if (c == "\\" && q == "\"") i++; else if (c == q) break }
        w = substr(s, i + 1); tl[f] = !runs(w); ex[f] = execs(w)
        index_line(k, w, 0); return
      }
      tl[f] = !runs(s); ex[f] = execs(s)
      if (s ~ /(^|[[:space:];&|(])case[[:space:]].*[[:space:]]in([[:space:]]|$)/) cz[f]++
      if (cz[f] && s ~ /(^|[[:space:];&|])esac([[:space:];)]|$)/) cz[f]--
      # A case label (`gate)`) names a value, not a call, inside an open case (cz[f]) only: a `)` that
      # closes a `$(` or a subshell is not one.
      if (cz[f] && ds[f] != 1 && substr(pq[f], length(pq[f])) != "(" && match(s, /^[[:space:]]*[A-Za-z0-9_.*-]+([[:space:]]*\|[[:space:]]*[A-Za-z0-9_.*-]+)*\)/) && substr(s, RLENGTH + 1, 1) != ")")
        s = substr(s, RLENGTH + 1)
      if (ds[f] == 0) {
        if ((key !~ /^T/ && fname[key] !~ /(^| )main( |$)/) || !match(s, /(^|[[:space:];&|{(])case[[:space:]]+"?\$\{?1(:?[-=][^}" ]*)?\}?"?[[:space:]]+in([[:space:]]|$)/)) { index_line(key, s, 0); return }
        rs = RSTART; rl = RLENGTH
        index_line(key, substr(s, 1, rs - 1), 0)
        rest = substr(s, rs + rl); ds[f] = 1; dd[f] = 0
      } else rest = s
      while (rest !~ /^[[:space:]]*$/) {
        if (ds[f] == 1) {
          if (rest ~ /^[[:space:]]*#/) return
          if (rest ~ /^[[:space:]]*esac([^A-Za-z0-9_]|$)/) { sub(/^[[:space:]]*esac/, "", rest); ds[f] = 0; feed(f, key, rest, 0); return }
          if (!match(rest, /^[[:space:]]*\(?[^()|[:space:]]+([[:space:]]*\|[[:space:]]*[^()|[:space:]]+)*[[:space:]]*\)/)) { bad[f] = 1; ds[f] = 0; index_line(key, rest, 0); return }
          rl = RLENGTH; lab = substr(rest, 1, rl - 1); rest = substr(rest, rl + 1)
          gsub(/[[:space:]()]/, "", lab); k = split(lab, a, "|"); lab = ""
          for (i = 1; i <= k; i++) lab = lab " " (a[i] ~ /^[A-Za-z][A-Za-z0-9_-]*$/ ? a[i] : "*")
          dk[f] = ++ids; ffile[dk[f]] = f; armlab[dk[f]] = lab; ds[f] = 2; dd[f] = 0
          continue
        }
        if (rest ~ /(^|[[:space:];&|({])set[[:space:]]+--/) bad[f] = 1
        q = ""; n = length(rest); stop = 0
        for (i = 1; i <= n; i++) {
          c = substr(rest, i, 1)
          if (q != "") { if (c == "\\" && q == "\"") i++; else if (c == q) q = ""; continue }
          if (c == "\\") { i++; continue }
          if (c == "\"" || c == "\047") { q = c; continue }
          p = i > 1 ? substr(rest, i - 1, 1) : " "
          if (c == "#" && p ~ /[[:space:];&|(]/) break
          if (c == ";" && substr(rest, i + 1, 1) == ";") { if (dd[f] == 0) { stop = i; break } i++; continue }
          if (p ~ /[[:space:];&|({]/) {
            w = substr(rest, i, 5)
            if (w ~ /^case([^A-Za-z0-9_]|$)/) { dd[f]++; i += 3 }
            else if (w ~ /^esac([^A-Za-z0-9_]|$)/) { if (dd[f] > 0) { dd[f]--; i += 3 } else { stop = -i; break } }
          }
        }
        if (stop == 0) { index_line(dk[f], rest, 0); return }
        index_line(dk[f], substr(rest, 1, (stop > 0 ? stop : -stop) - 1), 0)
        rest = substr(rest, stop > 0 ? stop + 2 : -stop); ds[f] = 1
      }
    }
    BEGIN {
      maxd = ENVIRON["PICK_DEPTH"] + 0
      k = split(ENVIRON["PICK_CHANGED_LIBS"], a, "\n"); for (i = 1; i <= k; i++) if (a[i] != "") chg[a[i]]
      k = split(ENVIRON["PICK_TOUCHED"], a, "\n"); for (i = 1; i <= k; i++) if (a[i] != "") add(a[i], "", 0)
      k = split(ENVIRON["PICK_EDGES"], a, "\n")
      for (i = 1; i <= k; i++) if (split(a[i], e, "\t") == 2) { rev[e[2]] = rev[e[2]] SUBSEP e[1]; fwd[e[1]] = fwd[e[1]] SUBSEP e[2]; srcd[e[2]] }
    }
    { ph[FILENAME] = hw[FILENAME]; pq[FILENAME] = qs[FILENAME]; span(FILENAME, FNR, $0) }
    $0 !~ /^[[:space:]]*#/ || (FILENAME, FNR) in H { feed(FILENAME, ((FILENAME, FNR) in sid) ? sid[FILENAME, FNR] : "T" FILENAME, $0, (FILENAME, FNR) in H) }
    END {
      finish()
      for (f in ds) if (ds[f]) bad[f] = 1
      # Shortest depth first, so a body reached by two paths counts at the nearer one (a plain queue
      # reaches a name one file out before a later name in the same file).
      for (lv = 0; lv <= maxq; lv++) for (qi = 1; qi <= qn; qi++) if (QD[qi] == lv) {
        n = QN[qi]; sc = QS[qi]; d = QD[qi]; if (n in idx) hitlist(idx[n], sc, d)
        split("", P); prefixes(n, P); for (p in P) if (p in pidx) hitlist(pidx[p], sc, d)
      }
      for (q in T) { split(q, qa, SUBSEP); if (qa[2] == "" || qa[2] in srcd) print "N " qa[1] }
      for (f in reach) print "R " f
      for (f in top) print "F " f
      for (k in vhit) { n = split(armlab[k], a, " "); for (i = 1; i <= n; i++) print "V " ffile[k] "\t" a[i] }
      for (k in armlab) if (!bad[ffile[k]]) { n = split(armlab[k], a, " "); for (i = 1; i <= n; i++) if (a[i] != "*") print "A " ffile[k] "\t" a[i] }
    }'
# _test_pick_close <touched names> <files> [<changed libs> [<depth>]]: the touched names closed over
# calls through the function bodies of <files>. Prints `N <name>` for each touched name a test can
# call, `R <file>` for each file with code that calls a touched name it can see, and `F <file>` for
# each whose top-level code does. A name is visible only to the files that share a process with its
# file (_test_pick_edges), so two tools' `main` are two functions; a word in a trailing comment is not
# a call, nor one a line carries as data (code(): a multi-word quote, a single-quoted program no shell
# runs, the names after local or read, a hyphenated command's arguments, a case label). <depth> is
# how many files out a call is followed (default no limit). Limit: a name held in a variable set
# elsewhere, or built for eval, is not seen, nor one run from a multi-word string (`c="f -x"; $c`) or
# handed to a hyphenated wrapper (`with-lock f`); the tree had neither at ar-9354. Why: ar-8039 (a one-function change to origin-repo.sh
# picked 235 of 363 unit files); ar-9354 (jq comments and strings that said `gate` tied most
# fleet-dispatch functions to it).
_test_pick_close() {
  local -a libs=()
  local f
  while read -r f; do [ -n "$f" ] && [ -f "$_TEST_PICK_REPO/$f" ] && libs+=("$f"); done <<<"$2"
  [ "${#libs[@]}" -gt 0 ] || libs=(/dev/null)
  (cd "$_TEST_PICK_REPO" && PICK_TOUCHED=$1 PICK_DEPTH=${4-99} PICK_CHANGED_LIBS=${3-} PICK_EDGES=$(_test_pick_edges "$2") awk "$_TEST_PICK_SPAN_AWK$_TEST_PICK_TOK_AWK$_TEST_PICK_CLOSE_AWK" "${libs[@]}")
}

# _test_pick_pkg_entries <changed paths>: the entry point `.local/src/<tool>/<tool>` of each tool folder
# a changed .py file sits under, for a Python tool split into a package beside its entry (schedules-sync,
# ar-6827): a test names the command, not the part, so a change to a part picked none of its tests.
_test_pick_pkg_entries() {
  local f t
  while read -r f; do
    t="$(sed -nE 's#^\.local/src/([^/]+)/.*\.py$#\1#p' <<<"$f")"
    [ -n "$t" ] && [ -f "$_TEST_PICK_REPO/.local/src/$t/$t" ] && echo ".local/src/$t/$t"
  done <<<"$1"
  return 0
}

# _test_pick_links <paths>: each .local/bin symlink whose target is one of the .local/src paths
# given, since a test may name the command on PATH and not the tool folder's entry point.
_test_pick_links() {
  grep -q '^\.local/src/' <<<"$1" || return 0
  local l
  for l in "$_TEST_PICK_REPO"/.local/bin/*; do
    [ -L "$l" ] || continue
    grep -qxF "$(realpath -m --relative-to="$_TEST_PICK_REPO" "$l")" <<<"$1" && echo ".local/bin/${l##*/}"
  done
}

# test_picked <changed paths, one a line> <test path, repo-relative>, the test's text on stdin:
# status 0 when that test is picked. A test is picked when it or a file it loads from beside it
# changed, or it names a script that sources a changed .sh file (_test_pick_expand), or its text with what it loads names a changed file's basename (not as a stub, a fake written by redirect, an
# assertion's expected text, an argument or a stem, or a directory) or a directory a changed file sits under as `<dir>/` or `<dir>/*...` (a glob such as
# `.claude/hooks/stop-post.d/*.sh`), or a script it runs as `$REPO_ROOT/<path>` (or through a
# helper's variable for one) names a changed path in its code, or a test-side file it runs as
# `$BATS_TEST_DIRNAME/../<dir>/<file>` changed or names that directory, or it names a changed fixture
# entry; a change to the shared harness (helpers, vendor, fixtures/basic, Makefile, run-bats.sh)
# picks every file.

# _test_pick_unstub: stdin to stdout, each `stub <name> '<body>'` line without the uses of <name>
# inside its quoted body, which are the fake naming itself. A use that is part of a path (a
# passthrough's `exec "$REPO_ROOT/.local/bin/<name>"`) or anything after the body stays.
_test_pick_unstub() {
  awk '{
    if (!match($0, /(^|[[:space:];&|(])stub[[:space:]]+[^[:space:]]+[[:space:]]+["'"'"']/)) { print; next }
    head = substr($0, 1, RSTART + RLENGTH - 1); rest = substr($0, RSTART + RLENGTH)
    q = substr(head, length(head), 1); name = head
    sub(/[[:space:]]+.$/, "", name); sub(/.*stub[[:space:]]+/, "", name)
    for (i = 1; i <= length(rest); i++) {
      c = substr(rest, i, 1)
      if (q == "\"" && c == "\\") i++
      else if (c == q) break
    }
    body = substr(rest, 1, i - 1); tail = substr(rest, i); out = ""
    while ((n = index(body, name)) > 0) {
      pre = substr(body, n - 1, 1); post = substr(body, n + length(name), 1)
      if (n > 1 && pre ~ /[A-Za-z0-9_.\/-]/ || post ~ /[A-Za-z0-9_.\/-]/) out = out substr(body, 1, n + length(name) - 1)
      else out = out substr(body, 1, n - 1)
      body = substr(body, n + length(name))
    }
    print head out body tail
  }'
}

# _test_pick_unfake: stdin to stdout without the two kinds of line whose script names are text, not a
# use: an assertion's expected text (`assert_output 'DONE ... until fleet-dispatch reap closes it'`,
# the words a report prints or a stub's call log records) when it runs no command ($( or a backtick),
# and a fake written by redirect (`printf '...' > "$SANDBOX/bin/<name>"`, `cat > "$SANDBOX/bin/<name>" <<EOF`),
# or the `chmod +x` of one, which shadows <name> as `stub <name>` does (_test_pick_unstub): the uses
# of <name> before the target go, and every `$VAR/bin/<name>` path after it (the `chmod +x` after the
# write); a use after the target (`> $SANDBOX/bin/x && x kick`) and another path stay. agent_land/common.bash writes a fleet-dispatch
# fake for every test, so a fleet-dispatch change picked all 114 tests of the old agent_land_part2.bats, and
# fleet_sessions.bats asserts one sentence that names it (item ci-pr-shard-demand).
_test_pick_unfake() {
  awk '{
    if ($0 ~ /^[[:space:]]*(assert_(output|line|equal|called|not_called)|refute_(output|line))([[:space:]]|$)/ && $0 !~ /\$\(|`/) next
    if (match($0, />>?[[:space:]]*"?[^[:space:]">]*\/bin\/[A-Za-z0-9._-]+"?/)) {
      name = substr($0, RSTART, RLENGTH)
      rest = substr($0, 1, RSTART - 1); tl = substr($0, RSTART + RLENGTH)
    } else if ($0 ~ /^[[:space:]]*chmod[[:space:]]/ && match($0, /\$\{?[A-Za-z_][A-Za-z0-9_]*\}?\/bin\/[A-Za-z0-9._-]+/)) {
      name = substr($0, RSTART, RLENGTH)
      rest = substr($0, 1, RSTART - 1); tl = substr($0, RSTART + RLENGTH)
    } else { print; next }
    sub(/"$/, "", name); sub(/.*\//, "", name); out = ""
    re = name; gsub(/\./, "\\.", re)
    gsub("\"?\\$\\{?[A-Za-z_][A-Za-z0-9_]*\\}?/bin/" re "\"?", " ", tl)
    while ((n = index(rest, name)) > 0) {
      pre = substr(rest, n - 1, 1); post = substr(rest, n + length(name), 1)
      if (n > 1 && pre ~ /[A-Za-z0-9_.\/-]/ || post ~ /[A-Za-z0-9_.\/-]/) out = out substr(rest, 1, n + length(name) - 1)
      else out = out substr(rest, 1, n - 1)
      rest = substr(rest, n + length(name))
    }
    print out rest " " tl
  }'
}

# _test_pick_bare: stdin to stdout without each use of a changed command (_TEST_PICK_BARE) that is
# text, not a run of it: the name as an argument (`--by fleet-dispatch`, `echo "fleet-dispatch: ..."`,
# `run_row <date> fleet-dispatch BLOCKED`), or as the stem of another file (`fleet-dispatch.conf`).
# A bare name runs when it starts a command: first on its line or after `|`, `;`, `&`, `(`, `{`,
# a backtick or `!`, after `run` (and its flags), `exec`, `env`, `bash`, `source`, `timeout`, `then`
# and the other words that put a command next (the list below), after a `VAR=value` prefix, as the
# value of an assignment (`FD=fleet-dispatch`), or as the first word of a quoted body (`stub x
# 'fleet-dispatch kick'`, `bash -c 'fleet-dispatch kick'`). A name after a `/` is a path and stays,
# and so does every name on a `for` line or an array line, where the list is run later. Without
# this, 35 tests of 24 files that print `fleet-dispatch` as a runner name, a `--by` value or a
# report sentence ran on every fleet-dispatch change: 1,400 of the 6,445 predicted seconds of #3988
# (item ci-pr-shard-demand). A command a helper takes by name (`as_caller <name>`, `run_guard`) is text too: both
# are fakes named after the caller, not runs.
_test_pick_bare() {
  [ -n "$_TEST_PICK_BARE$_TEST_PICK_VERB_NAMES" ] || { cat; return 0; }
  PICK_BARE=$_TEST_PICK_BARE$'\n'$_TEST_PICK_VERB_NAMES awk 'BEGIN {
      n = split(ENVIRON["PICK_BARE"], nm, "\n"); for (i = 1; i <= n; i++) if (nm[i] != "") set[nm[i]] = 1
      split("run exec env then do else elif if while until command time timeout nohup sudo xargs bash sh source . eval watch setsid nice stdbuf flock && || !", w, " ")
      for (i in w) wr[w[i]] = 1
    }
    function runs(pre,   q, k, t, last, adj, j, w1) {
      adj = 0; q = pre
      if (substr(q, length(q), 1) ~ /["'"'"']/) { adj = 1; q = substr(q, 1, length(q) - 1) }
      sub(/[[:space:]]+$/, "", q)
      if (q == "" || q ~ /[|&;({`!=)]$/) return 1
      k = split(q, t, /[[:space:]]+/); last = t[k]; sub(/^["'"'"'(]+/, "", last)
      if (last in wr || last ~ /^-[0-9]+$|^--separate-stderr$|^--keep-empty-lines$/) return 1
      # A wrapper keeps its own arguments before the command: `timeout 10 X`, `nice -n 5 X`, `sudo -u u X`.
      for (j = k; j >= 1; j--) {
        w1 = t[j]; sub(/^["'"'"'(]+/, "", w1)
        if (w1 in wr) return 1
        if (w1 ~ /^-/ || w1 ~ /^[0-9][0-9a-z.]*$/ || (j > 1 && t[j - 1] ~ /^-[A-Za-z]$/)) continue
        break
      }
      if (adj && (last == "-c" || q ~ /^[[:space:]]*stub[[:space:]]+[^[:space:]]+$/)) return 1
      if (!adj && last ~ /^[A-Za-z_][A-Za-z0-9_]*=/) {
        # An assignment whose quoted value is still open holds the name in a sentence (HOLDS=<quote>fleet-lease: fleet-dispatch is ...).
        k = last; sub(/^[^=]*=/, "", k)
        return !(k ~ /^"/ && k !~ /^".+"$/) && !(k ~ /^'"'"'/ && k !~ /^'"'"'.+'"'"'$/)
      }
      return 0
    }
    {
      line = $0
      if (line ~ /^[[:space:]]*for[[:space:]]|=\(/) { print; next }
      rest = line; off = 0; out = ""
      while (match(rest, /[A-Za-z0-9_][A-Za-z0-9_-]*/)) {
        tok = substr(rest, RSTART, RLENGTH); pre = substr(line, 1, off + RSTART - 1)
        post = substr(rest, RSTART + RLENGTH, 2); pc = substr(pre, length(pre), 1)
        keep = 1
        if ((tok in set) && pc != ".") {
          if (post ~ /^\.[A-Za-z0-9]/) keep = 0
          else if (pc != "/" && post !~ /^[\/@]/ && !runs(pre)) keep = 0
        }
        out = out substr(rest, 1, RSTART - 1) (keep ? tok : "")
        off += RSTART + RLENGTH - 1; rest = substr(rest, RSTART + RLENGTH)
      }
      print out rest
    }'
}

# _test_pick_unpoint: stdin to stdout without each line that only points a variable at a lib
# _test_pick_expand narrowed (_TEST_PICK_LIBS), `export PROJECT_NAME_LIB="$REPO_ROOT/<lib>"`, when
# no other line uses that variable: it hands the lib to the script under test, whose source line
# _test_pick_expand judged. agent_land/common.bash has that line for every agent_land test, and 37
# files named project-name.sh only there (#4622, ar-7619). A test that sources, runs or reads the
# variable keeps the line.
_test_pick_unpoint() {
  PICK_LIBS=$_TEST_PICK_LIBS awk '
    BEGIN { n = split(ENVIRON["PICK_LIBS"], a, "\n"); for (i = 1; i <= n; i++) if (a[i] != "") lib[a[i]] }
    { L[NR] = $0 }
    match($0, /^[[:space:]]*(export[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*=["\047]?\$\{?REPO_ROOT\}?\/[A-Za-z0-9._\/-]+["\047]?([[:space:]]+#.*)?$/) {
      v = $0; sub(/^[[:space:]]*(export[[:space:]]+)?/, "", v); p = v; sub(/=.*/, "", v)
      sub(/^[^=]*=["\047]?\$\{?REPO_ROOT\}?\//, "", p); sub(/["\047]?([[:space:]]+#.*)?$/, "", p)
      if (p in lib) { ptr[NR] = v; next }
    }
    { s = $0; while (match(s, /\$\{?[A-Za-z_][A-Za-z0-9_]*/)) { u = substr(s, RSTART, RLENGTH); sub(/^\$\{?/, "", u); used[u]; s = substr(s, RSTART + RLENGTH) } }
    END { for (i = 1; i <= NR; i++) if (!(i in ptr) || ptr[i] in used) print L[i] }'
}

# _test_pick_hop_readable <path>: whether the one-level script hop may read <path> through
# uncomment, whose awk runs per character. Only a small text file: session_send.bats names the
# git-ignored 28 MB .local/src/agent-panel/target/debug/agent-panel, and pick.sh ui spun on it for
# hours (ar-6686). A script is far under the cap; a binary has a NUL in its first block. LC_ALL=C
# makes grep -I mean NUL only, not invalid UTF-8 (a script with a stray Latin-1 byte stays read).
_TEST_PICK_HOP_MAX=${_TEST_PICK_HOP_MAX:-1048576}
_test_pick_hop_readable() {
  [ -f "$1" ] || return 1
  [ "$(wc -c <"$1")" -le "$_TEST_PICK_HOP_MAX" ] || return 1
  LC_ALL=C grep -qI . "$1"
}

# _test_pick_otherdir: stdin to stdout without each changed word that ends a path in another
# directory: `<dir>/<word>` where <dir> is a literal name (not a variable, `.` or `..`) other than
# the one its changed file sits in. `mkdir -p "$HOME/.config/fleet-bench"` names a config
# directory, not .local/bin/fleet-bench (ar-3036); `$REPO_ROOT/.local/bin/fleet-bench` and
# `"$BIN/fleet-bench"` stay.
_test_pick_otherdir() {
  [ -n "$_TEST_PICK_PARENTS$_TEST_PICK_VERB_PARENTS" ] || { cat; return 0; }
  # The pairs go through the environment: a -v value with a newline in it fails in BSD awk.
  PICK_PARENTS=$_TEST_PICK_PARENTS$'\n'$_TEST_PICK_VERB_PARENTS awk 'BEGIN {
      n = split(ENVIRON["PICK_PARENTS"], l, "\n")
      for (i = 1; i <= n; i++) { split(l[i], f, "\t"); if (!(f[1] in dirs)) names[++k] = f[1]; dirs[f[1]] = dirs[f[1]] " " f[2] " " }
    }
    {
      for (i = 1; i <= k; i++) {
        name = names[i]; s = $0; out = ""
        while ((j = index(s, "/" name)) > 0) {
          pre = substr(s, 1, j - 1); post = substr(s, j + 1 + length(name), 1); keep = 1
          if (post !~ /[A-Za-z0-9_-]/ && match(pre, /[A-Za-z0-9._-]+$/)) {
            dir = substr(pre, RSTART); before = substr(pre, RSTART - 1, 1)
            if (dir != "." && dir != ".." && before != "$" && before != "{" && index(dirs[name], " " dir " ") == 0) keep = 0
          }
          out = out substr(s, 1, j) (keep ? name : ""); s = substr(s, j + 1 + length(name))
        }
        $0 = out s
      }
      print
    }'
}

# _test_pick_path_named <changed> <text>: status 0 when the text names a changed shared basename as
# `<parent>/<name>`, other than as the tail of a longer path that is a tracked file which did not
# change. fleet_dispatch/common.bash reads .local/src/notes-cli/src/projects/shape.rs, so a change to
# hub-core's or agent-web's src/projects.rs picked every fleet_dispatch*.bats file (ar-3036).
_test_pick_path_named() {
  local tok c f other
  while read -r tok; do
    [ -n "$tok" ] || continue
    while read -r c; do
      case "$tok" in "$c" | */"$c") return 0 ;; esac
      case "$c" in "$tok" | */"$tok") return 0 ;; esac
    done <<<"$1"
    other=
    while read -r f; do
      case "$tok" in "$f" | */"$f") other=1 && break ;; esac
    done <<<"$_TEST_PICK_SHARED_FILES"
    [ -n "$other" ] || return 0
  done < <(grep -oE "[A-Za-z0-9._/-]*($_TEST_PICK_PATHS_RE)" <<<"$2")
  return 1
}

# _test_pick_word_hit <test text> [<original text> <loaded helper files>]: status 0 when the text names a changed file's basename, or names
# a script of _TEST_PICK_COND_WORDS and calls a touched function itself (_test_pick_expand). A basename
# counts where it can name the file. A shared basename (README.md, SKILL.md) is matched as
# `<parent dir>/<name>` (_test_pick_path_named). For any other, dropped first: comments (uncomment)
# and @test titles (prose), `stub <name>` and the fake's own quoted body (a fake stands in for it),
# `<name>/` (a directory of that name, such as ~/.config/agentctl/), a path in another directory
# that ends in it (_test_pick_otherdir) and `<name>@` (a systemd unit). Without these,
# unit/fleet_dispatch/fleet_dispatch_candidates.bats, a third of the unit tier, was picked by 33 of
# 40 commits on main, and `stub store-sync 'echo "store-sync $*" >>calls.log'` picked every
# fleet_dispatch*.bats file on a store-sync change (ar-3036).
_test_pick_word_hit() {
  [ -n "$_TEST_PICK_WORDS$_TEST_PICK_COND_WORDS$_TEST_PICK_VERB_ENT" ] || return 1
  local t vt f
  local -a vinc=()
  t="$(_test_pick_norm <<<"$1")"
  [ -n "$_TEST_PICK_WORDS" ] && grep -qE "$_TEST_PICK_WORDS" <<<"$t" && return 0
  [ -n "$_TEST_PICK_COND_WORDS" ] && grep -qE "$_TEST_PICK_COND_WORDS" <<<"$t" && _test_pick_calls < <(uncomment <<<"$1") && return 0
  [ -n "$_TEST_PICK_VERB_ENT" ] || return 1
  # The verb is read in the test's own text and the helper functions it calls, not a helper's whole text (ar-8506).
  while IFS= read -r f; do [ -z "$f" ] || vinc+=("$_TEST_PICK_REPO/$f"); done <<<"${3-}"
  vt="$(_test_pick_scope ${vinc[@]+"${vinc[@]}"} <<<"${2-$1}")"
  _test_pick_verb_hit "$(_test_pick_norm <<<"$vt")"
}

# _test_pick_norm: a test's text on stdin to stdout as _test_pick_word_hit reads it: without the stubs'
# and fakes' own words, comments, a name in another directory or one that is text and not a run, the
# @test title, and each path reduced to its last part.
_test_pick_norm() {
  _test_pick_unstub | _test_pick_unfake | uncomment | _test_pick_otherdir | _test_pick_bare | sed -E 's/^@test[[:space:]]+("[^"]*"|'"'"'[^'"'"']*'"'"')//
    s/(^|[[:space:];&|(])stub[[:space:]]+[^[:space:]]+/\1stub/g; s#[A-Za-z0-9._-]+[/@]#/#g'
}

# _test_pick_scope <test text on stdin> <helper files...>: the text with each helper file cut to its
# top-level lines and the functions the text calls, to any depth. A helper that many tests load holds
# every test's setup, so its text names the entry for tests that never call that function:
# fleet_dispatch/common.bash has a `stub fleet-dispatch` passthrough and a `refuses` runner that 99
# files carried (ar-8506). A function is a column-0 `name() {` that ends at a column-0 `}` or on its
# own line; a file with a function it cannot read to the end stays whole. setup and teardown run
# without a call.
_test_pick_scope() {
  awk '
    # The plain words of a line (a comment, a @test title and a word with a - . / or $ in it are no call).
    function tokens(s) {
      if (s ~ /^[[:space:]]*#/) return
      sub(/^@test[[:space:]]+("[^"]*"|\047[^\047]*\047)/, "@test", s); sub(/[[:space:]]#.*$/, "", s)
      while (match(s, /[^[:space:];&|()<>"`{}\047]+/)) { w = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH); if (w ~ /^[A-Za-z_][A-Za-z0-9_]*$/) used[w] }
    }
    function endfile(   i) {
      if (fn != "") { force[prev]; for (i = 1; i <= nl; i++) { print cur[i]; tokens(cur[i]) } }
      fn = ""; nl = 0
    }
    BEGIN { split("setup teardown setup_file teardown_file setup_suite teardown_suite", a, " "); for (i in a) used[a[i]] }
    FILENAME == "/dev/stdin" { print; tokens($0); next }
    FNR == 1 { endfile(); prev = FILENAME }
    {
      cur[++nl] = $0
      if (fn == "") {
        if ($0 ~ /^(function[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*[[:space:]]*(\(\))?[[:space:]]*\{/ && ($0 ~ /^function[[:space:]]/ || $0 ~ /^[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)/)) {
          name = $0; sub(/^function[[:space:]]+/, "", name); sub(/[^A-Za-z0-9_].*$/, "", name)
          o = gsub(/\{/, "{", $0); c = gsub(/\}/, "}", $0)
          body[name] = body[name] "\n" $0; bfile[name] = FILENAME
          if (o == c && $0 ~ /\}[[:space:]]*(#.*)?$/) { nl = 0; next }
          fn = name; start = nl
          next
        }
        print; tokens($0); nl = 0
        next
      }
      body[fn] = body[fn] "\n" $0
      if ($0 ~ /^\}/) { fn = ""; nl = 0 }
    }
    END {
      endfile()
      do {
        ch = 0
        for (n in body) if (((n in used) || (bfile[n] in force)) && !(n in inc)) { inc[n]; print body[n]; tokens(body[n]); ch = 1 }
      } while (ch)
    }' /dev/stdin "$@"
}

# _test_pick_verb_hit <normalised text>: whether the text runs a narrowed entry (_test_pick_verbs) for
# a verb a touched name can reach. An occurrence of the entry counts unless the word after it is a
# plain verb no touched name reaches; no word, an option, a variable or an unknown verb counts. When
# the entry is safe to source its source lines are not occurrences: a test that sources it and calls
# a touched function is the conditional name's (_TEST_PICK_COND_WORDS).
_test_pick_verb_hit() {
  [ -n "$_TEST_PICK_VERB_ENT" ] || return 1
  local t=$1
  [ -z "$_TEST_PICK_VERB_GUARD" ] || t="$(grep -vE "$_TEST_PICK_SOURCE_RE" <<<"$t" || true)"
  ENT=$_TEST_PICK_VERB_ENT NO=$_TEST_PICK_VERB_NO CHG=$_TEST_PICK_VERB_CHG awk '
    # Whether the name is an argument of a command that only reads it: sed, grep, cat, a test.
    function reads(pre,   seg, w, n, k) {
      seg = pre
      while (match(seg, /[;&|(`]/)) seg = substr(seg, RSTART + 1)
      n = split(seg, w, /[[:space:]]+/); k = 1
      while (k <= n && (w[k] == "" || w[k] == "run" || w[k] ~ /^-/ || w[k] ~ /^[A-Za-z_][A-Za-z0-9_]*=/)) k++
      if (k > n) return 0
      sub(/^["\047]/, "", w[k])
      if (w[k] ~ /^(sed|grep|egrep|fgrep|rg|cat|head|tail|wc|ls|diff|cmp|stat|file|nl|shellcheck|test|\[|\[\[|readlink|realpath)$/) return 1
      return (w[k] ~ /^(ba)?sh$/ && w[k + 1] == "-n")
    }
    BEGIN {
      re = "(" ENVIRON["ENT"] ")"
      n = split(ENVIRON["NO"], nl, "\n"); for (i = 1; i <= n; i++) { split(nl[i], p, " "); no[p[1], p[2]] }
    }
    {
      line = $0; pos = 0
      while (match(line, re)) {
        s = RSTART; l = RLENGTH; name = substr(line, s, l)
        before = (pos + s > 1) ? substr($0, pos + s - 1, 1) : ""
        pre = substr($0, 1, pos + s - 1)
        rest = substr(line, s + l); pos += s + l - 1; line = rest
        if (before ~ /[A-Za-z0-9._-]/ || rest ~ /^[A-Za-z0-9._-]/) continue
        # A changed entry is also read as text: a test that reads it sees its comment.
        if (reads(pre)) { if (index(ENVIRON["CHG"], " " name " ")) { found = 1; exit } continue }
        if ((name, "*") in no) continue
        sub(/^["\047]/, "", rest); sub(/^[[:space:]]+/, "", rest)
        if (match(rest, /^[A-Za-z][A-Za-z0-9_-]*([[:space:]"\047;|&)]|$)/)) {
          v = rest; sub(/[^A-Za-z0-9_-].*$/, "", v)
          if ((name, v) in no) continue
        }
        found = 1; exit
      }
    }
    END { exit !found }' <<<"$t"
}


# The one-level read of a script is the same for every test that names it, so its readable verdict and its uncommented body are kept per script, for one change list and repo (one pick walks every file of a tier against one: ar-9359).
declare -gA _TEST_PICK_HOP_BODY=() _TEST_PICK_HOP_SKIP=()
_TEST_PICK_HOP_FOR=
# _test_pick_hop_hit <code>: whether a repo script the test code runs by path names the change.
# A repo script the test runs by path is read one level down, for the whole repo paths its code
# names: worktree_create_hook.bats runs worktree-remove.sh, which runs .local/src/tmux/worktree.sh
# by path, so #2127's worktree.sh change was not picked and went red on main (ar-4309). Only a
# changed path with a directory in it counts there, never a bare name, so a script that runs
# fifty commands by name picks no more tests than before. A top-level tests/<name>.sh counts too.
# A lib _test_pick_expand narrowed (_TEST_PICK_HOP_LIB) counts only off a source line, whose
# sourcer it judged, and only in a script that calls a touched function: such a line holds the
# path for a later `. "$VAR"` (`PROJECT_NAME_LIB="${PROJECT_NAME_LIB:-<path>}"`, in 12 scripts
# that source project-name.sh) or tests that it is there.
_test_pick_hop_hit() {
  [ -n "$_TEST_PICK_HOP$_TEST_PICK_HOP_LIB" ] || return 1
  local ref body
  if [ "$_TEST_PICK_HOP_FOR" != "${_TEST_PICK_EXT_FOR-}|$_TEST_PICK_REPO" ]; then
    _TEST_PICK_HOP_FOR="${_TEST_PICK_EXT_FOR-}|$_TEST_PICK_REPO" _TEST_PICK_HOP_BODY=() _TEST_PICK_HOP_SKIP=()
  fi
  while read -r ref; do
    case $ref in tests/[!/]*.sh) ;; tests/* | '') continue ;; esac
    if [ -z "${_TEST_PICK_HOP_BODY[$ref]+x}" ]; then
      if _test_pick_hop_readable "$_TEST_PICK_REPO/$ref"; then
        _TEST_PICK_HOP_BODY[$ref]="$(uncomment <"$_TEST_PICK_REPO/$ref")"
      else
        _TEST_PICK_HOP_BODY[$ref]= _TEST_PICK_HOP_SKIP[$ref]=1
      fi
    fi
    [ -z "${_TEST_PICK_HOP_SKIP[$ref]+x}" ] || continue
    body=${_TEST_PICK_HOP_BODY[$ref]}
    # Not a pipe: grep -q stops at the first match, and under the callers' pipefail the writer's
    # SIGPIPE on a large script would turn that match into a failure.
    [ -n "$_TEST_PICK_HOP" ] && grep -qE "$_TEST_PICK_HOP" <<<"$body" && return 0
    [ -n "$_TEST_PICK_HOP_LIB" ] && grep -qE "$_TEST_PICK_HOP_LIB" < <(grep -vE "$_TEST_PICK_SOURCE_RE" <<<"$body" || true) &&
      _test_pick_calls <<<"$body" && return 0
  done < <(grep -oE '\$\{?REPO_ROOT\}?/[A-Za-z0-9._/-]+' <<<"$1" | sed -E 's#^\$\{?REPO_ROOT\}?/##' | sort -u)
  return 1
}

# _test_pick_own <test path>: succeeds for a test under tests/<tier>/<tool>/ of a tool whose own lib
# reached a touched name of a lib many files source (_TEST_PICK_OWN).
_test_pick_own() {
  [ -n "$_TEST_PICK_OWN" ] && grep -qxF "$(sed -nE 's#^tests/[^/]+/([^/]+)/[^/]*$#\1#p' <<<"$1")" <<<"$_TEST_PICK_OWN"
}

test_picked() {
  grep -qE '^tests/(helpers|vendor|fixtures/basic)/|^tests/(Makefile|run-bats\.sh)$' <<<"$1" && return 0
  # The scripts that source a changed lib count as changed files, not as changed directories: the
  # ancestor-directory check at the end keeps the list as given, or `.local/bin/` in a test would
  # pick it for every lib change.
  local given=$1
  _test_pick_expand "$1"
  set -- "$_TEST_PICK_EXT" "$2"
  { grep -qxF "$2" <<<"$1" || _test_pick_own "$2"; } && return 0
  local text rel inc new more orig seen=$'\n'
  text="$(cat)" new=$text orig=$text
  # A file the test loads from beside it (`load 'fleet_dispatch/common'`) is part of its text, and
  # a change to it picks the test; so is a file that one loads, to any depth. bats resolves `load
  # x` against the test's own directory, as x.bash and then x. The shared harness (../helpers,
  # ../vendor) is matched above.
  while [ -n "$new" ]; do
    more=
    while read -r rel; do
      case $rel in ../* | /*) continue ;; esac
      grep -qxF -e "${2%/*}/$rel.bash" -e "${2%/*}/$rel" <<<"$1" && return 0
      inc="${2%/*}/$rel.bash"
      [ -f "$_TEST_PICK_REPO/$inc" ] || inc="${2%/*}/$rel"
      [ -f "$_TEST_PICK_REPO/$inc" ] || continue
      [[ $seen == *$'\n'"$inc"$'\n'* ]] && continue
      seen+=$inc$'\n'
      more+=$'\n'"$(cat "$_TEST_PICK_REPO/$inc")"
    done < <(sed -nE "s/^[[:space:]]*load[[:space:]]+['\"]?([^'\" ]+).*/\1/p" <<<"$new")
    text+=$more new=$more
  done
  # A shared helper that reads a repo file for the tests that load it names that file as the default
  # of an expansion (panel.bash: TMUX_CONF="${TMUX_CONF:-$REPO_ROOT/.tmux.conf}", which bind_for
  # reads; hypr.bash: "${2:-$REPO_ROOT/.config/hypr}"), so a test that loads it names the file:
  # watch_bind.bats asserts binds only through bind_for, and #2276's .tmux.conf change was not picked
  # and passed CI against the old bind (ar-2652). Only a default counts: sandbox.bash names every
  # subject as a plain path, and those are the tests' to name. No helper loads another.
  while read -r rel; do
    [ -f "$_TEST_PICK_REPO/tests/helpers/$rel.bash" ] || continue
    while read -r inc; do
      # A directory default ends in a slash, so the ancestor-directory check below reads it as one.
      if [ -d "$_TEST_PICK_REPO/$inc" ]; then inc=${inc%/}/; elif [ ! -f "$_TEST_PICK_REPO/$inc" ]; then continue; fi
      text+=$'\n'"\$REPO_ROOT/$inc"
    done < <(grep -oE '\$\{[A-Za-z0-9_]+:?[-=]\$\{?(REPO_ROOT|TESTS_DIR)\}?/[^"}[:space:]]+\}' \
      "$_TEST_PICK_REPO/tests/helpers/$rel.bash" |
      sed -E 's#^\$\{[A-Za-z0-9_]+:?[-=]\$\{?##; s#\}$##; s#^TESTS_DIR\}?/#tests/#; s#^REPO_ROOT\}?/##')
  done < <(sed -nE "s#^[[:space:]]*load[[:space:]]+['\"]?\.\./helpers/([^'\" ]+).*#\1#p" <<<"$text")
  # A test-side file the test runs from a sibling directory of tests/ (`node --test
  # "$BATS_TEST_DIRNAME/../agent-web/readers.test.mjs"`) picks the test when it changes, and the
  # directories it names count as the test's (the last check below): readers.test.mjs reads
  # .local/src/agent-web/src/, so #3200's change there was not picked and went red on main
  # (ar-4674). Its words do not count: the node tests quote `agent-ask` as text a card shows. helpers
  # and vendor are the harness above; a fixture is data, matched below. A file directly in tests/
  # (pick.sh, shard.sh) is one the test names by basename already; read for its directories, it
  # would pick pick.bats and shard.bats on almost every change.
  local up=${2%/*} side=
  case $up in */*) up=${up%/*} ;; *) up=. ;; esac
  while read -r rel; do
    case $rel in helpers/* | vendor/* | fixtures/* | */) continue ;; */*) ;; *) continue ;; esac
    inc="$up/$rel"
    grep -qxF "$inc" <<<"$1" && return 0
    [ -f "$_TEST_PICK_REPO/$inc" ] || continue
    [[ $seen == *$'\n'"$inc"$'\n'* ]] && continue
    seen+=$inc$'\n'
    side+=$'\n'"$(cat "$_TEST_PICK_REPO/$inc")"
  done < <(grep -oE '\$\{?BATS_TEST_DIRNAME\}?/\.\./[A-Za-z0-9_-][A-Za-z0-9._/-]*' <<<"$text" | sed -E 's#^[^/]*/\.\./##' | sort -u)
  # A script the shared helpers name for every test (sandbox.bash: AGENT_ASK="$REPO_ROOT/.local/bin/
  # agent-ask") is named where the test's code uses its variable: questions_panel.bats runs agent-ask
  # only as "$AGENT_ASK", so #2385's agent-ask change was not picked and went red on main (ar-4309).
  local var ref code
  _test_pick_aliases
  code="$(uncomment <<<"$text")"
  if [ -n "$_TEST_PICK_ALIAS_RE" ]; then
    while read -r var ref; do
      code+=$'\n'"\$REPO_ROOT/$ref" text+=$'\n'"\$REPO_ROOT/$ref"
    done < <(grep -oE "$_TEST_PICK_ALIAS_RE" <<<"$code" | sed -E 's/^\$\{?([A-Za-z0-9_]+).*/\1/' | sort -u |
      awk 'NR==FNR {u[$1]; next} ($1 in u)' - <(printf '%s\n' "$_TEST_PICK_ALIASES"))
  fi
  _test_pick_names "$1"
  _test_pick_hop_hit "$code" && return 0
  local named=$text
  [ -z "${_TEST_PICK_LIBS-}" ] || named="$(_test_pick_unpoint <<<"$text")"
  [ -n "$_TEST_PICK_PATHS" ] && _test_pick_path_named "$1" "$named" && return 0
  _test_pick_word_hit "$named" "$orig" "$seen" && return 0
  # A fixture is data for the tests that name it, so a change under tests/fixtures/<top> picks
  # those, not the whole tier: a comms-lint fixture ran every file of both tiers (#3040, 6.3 min).
  # basic, which sandbox_init seeds by default, is the harness above.
  [ -n "$_TEST_PICK_FIXTURES" ] && grep -qE "$_TEST_PICK_FIXTURES" <<<"$text" && return 0
  # Every ancestor directory of a changed path, regex-escaped, as one alternation; a caller
  # loops over every test file with one change list, so it is built once per list.
  if [ "${_TEST_PICK_FOR-}" != "$given" ]; then
    _TEST_PICK_FOR="$given"
    _TEST_PICK_DIRS="$(awk -F/ '{p=$1; for (i=2; i<=NF; i++) {if (!(p in s)) {s[p]; e=p
          gsub(/[][\\.*^$+?(){}|]/, "\\\\&", e); o=o (o==""?"":"|") e}; p=p "/" $i}}
          END {printf "%s", o}' <<<"$given")"
  fi
  [ -n "$_TEST_PICK_DIRS" ] || return 1
  # A reference starts the path or follows a root: `$VAR/`, `"$VAR"/`, `${VAR}/`, `~/`, `./`,
  # `../` or `$(...)/`; after any other `/` it is a deeper directory of the same name
  # (`.local/src/docs/` is not `docs/`). After the slash comes `*`, a quote, a space, `)`, `;`
  # or the line end, so `<dir>/<file>` is a path to one file, not to the directory. A copy's
  # destination is not a reference (_test_pick_undest); nor is a comment (ar-8506).
  local start='(^|[^A-Za-z0-9._/-]|(\$\{?[A-Za-z_][A-Za-z0-9_]*\}?"?|~|\.\.?|\))/)'
  local after='($|[*"'"'"'[:space:]);])'
  grep -qE "$start($_TEST_PICK_DIRS)/$after" <<<"$code$side" &&
    grep -qE "$start($_TEST_PICK_DIRS)/$after" <<<"$(_test_pick_undest <<<"$code$side")"
}

# _test_pick_undest: stdin to stdout without the last word of each cp, mv, ln or install line, the
# place it writes to, which reads nothing of a repo directory of the same name. fleet_dispatch/
# common.bash copies one file into "$HOME/.config/shared-hooks/", and #4622's comment moved in
# .config/shared-hooks/project-name.sh picked all 39 files that load it (ar-7619). The source stays,
# so copying the directory itself still picks.
_test_pick_undest() {
  sed -E '/(^|[;&|({])[[:space:]]*(cp|mv|ln|install)[[:space:]][^;&|]*$/ s/[[:space:]]+("[^"]*"|'"'"'[^'"'"']*'"'"'|[^[:space:]"'"'"']+)[[:space:]]*$//'
}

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

# _test_pick_trace_sums <dir>: `<file>\t<function>\t<sums>\t<ids>` for each function of the scope's
# files at HEAD, and `<file>\t(top)\t<sum>\t<id>` for the top-level code less its comment and blank
# lines; <dir>/<id> holds the text summed (sha1). A name defined twice in a file has one sum and id
# each, comma-joined. A file span() cannot read is the line `-\t<file>`.
_test_pick_trace_sums() {
  local dir=$1 f k=0 files=() srcs=()
  while read -r f; do
    [ -n "$f" ] || continue
    k=$((k + 1))
    git -C "$_TEST_PICK_REPO" show "HEAD:$f" >"$dir/src.$k" 2>/dev/null || return 1
    files+=("$f") srcs+=("src.$k")
  done < <(_test_pick_trace_files)
  [ "$k" -gt 0 ] || return 0
  (cd "$dir" && PICK_FILES=$(printf '%s\n' "${files[@]}") awk "$_TEST_PICK_SPAN_AWK"'
    # The index comes from the file name, src.<k>: an empty file has no first record to count.
    FNR == 1 { k = substr(FILENAME, 5) + 0 }
    { span(k, FNR, $0); line[k, FNR] = $0; n[k] = FNR }
    END {
      finish(); nf = split(ENVIRON["PICK_FILES"], name, "\n")
      for (f = 1; f <= nf; f++) {
        if (bad[f]) { print "-\t" name[f] > "index"; continue }
        printf "" >> ("t" f)
        for (i = 1; i <= n[f]; i++) {
          if ((f, i) in sid) out = sid[f, i]
          else if (line[f, i] !~ /^[[:space:]]*(#|$)/ || (f, i) in H) out = "t" f
          else continue
          if (out != last) { if (last != "") close(last); last = out }
          print line[f, i] >> out
        }
        print "t" f "\t" name[f] "\t(top)" > "index"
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
      { k = $2 FS $3
        if (k in sums) { sums[k] = sums[k] "," sum[$1]; ids[k] = ids[k] "," $1 } else { o[++n] = k; sums[k] = sum[$1]; ids[k] = $1 } }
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
# run called a function the change reaches and `R <name>` for each such function (test_pick_trace).
_test_pick_trace_read() {
  local map=$1
  [[ $map == /* ]] || map=$PWD/$map
  (cd "$2" && awk -F'\t' "$_TEST_PICK_TOK_AWK"'
    FILENAME == ARGV[1] {
      if ($1 == "F") mapsum[$2 FS $3] = $4
      else if ($1 == "T") mapt[$2] = $3
      else if ($1 == "C") calls[$3 FS $4] = calls[$3 FS $4] "\n" $2
      next
    }
    FILENAME == ARGV[2] {
      if ($1 == "-") { print "W\tspan() cannot read " $2 " at HEAD"; bad = 1; exit }
      k = $1 FS $2; if (!(k in mapsum) || mapsum[k] != $3) { D[k]; ids[k] = $4 }
      next
    }
    { if (!($1 in mapt) || mapt[$1] == "-" || mapt[$1] != $2) print "S\t" $1 }
    END {
      if (bad) exit
      n = split(ENVIRON["PICK_S0"], a, "\n")
      for (i = 1; i <= n; i++) if (a[i] != "") {
        split(a[i], kf, "\t"); k = kf[1] FS kf[2]
        if (!(k in mapsum)) { print "W\t" kf[2] " in " kf[1] " is not in the map"; exit }
        inS[k]; sname[kf[2]]; prefixes(kf[2], P)
      }
      # What each function that changed since the map names: a word that can call (scan()), or a
      # name it builds (`"cmd_$v"`), as " w " and " b:w ".
      for (k in D) {
        split("", c); split("", b); m = split(ids[k], il, ",")
        for (j = 1; j <= m; j++) while ((getline ln < il[j]) > 0) scan(ln, c, b)
        for (j = 1; j <= m; j++) close(il[j])
        s = " "; for (t in c) s = s t " "; for (t in b) s = s "b:" t " "; names[k] = s
      }
      for (more = 1; more; ) {
        more = 0
        for (k in D) if (!(k in inS)) {
          hit = ""
          for (t in sname) if (index(names[k], " " t " ")) { hit = t; break }
          if (hit == "") for (t in P) if (index(names[k], " b:" t " ")) { hit = t; break }
          if (hit == "") continue
          split(k, kf, FS)
          if (kf[2] == "(top)") { print "W\tthe top-level code of " kf[1] " changed since the map and names " hit; exit }
          if (!(k in mapsum)) { print "W\t" kf[2] " in " kf[1] " is new since the map and names " hit; exit }
          inS[k]; sname[kf[2]]; prefixes(kf[2], P); more = 1
        }
      }
      for (k in inS) { m = split(calls[k], tl, "\n"); for (j = 2; j <= m; j++) print "H\t" tl[j] }
      for (t in sname) print "R\t" t
    }' "$map" sums tests)
}

# _test_pick_trace_since <map sha> <base> <names>: each file outside the scope that changed from the map's
# commit to the base and whose added lines name one of <names> (one a line) or a traced tool (fleet-dispatch,
# agent-queue), one a line. Such a file may call into the scope in a way the trace never saw (a script that
# now runs `agent-queue add`), so the tests that run it are judged by the read (test_pick_trace). A test
# file of the fast tiers and a .bash beside it are left out: their own change since the map already marks
# them (_test_pick_trace_tests' blobs).
_test_pick_trace_since() {
  local tools=${_TEST_PICK_TRACE_RE#*\(}
  tools=${tools%%\)*}
  git -C "$_TEST_PICK_REPO" -c core.quotePath=false diff -U0 --no-color --no-ext-diff --no-renames "$1" "$2" |
    PICK_NAMES=$3$'\n'${tools//|/$'\n'} PICK_RE=$_TEST_PICK_TRACE_RE awk '
      BEGIN { n = split(ENVIRON["PICK_NAMES"], a, "\n"); for (i = 1; i <= n; i++) if (a[i] != "") N[a[i]] }
      /^\+\+\+ / {
        f = substr($0, 5)
        if (f !~ /^b\//) { f = ""; next }
        f = substr(f, 3)
        if (f ~ ENVIRON["PICK_RE"] || f ~ /^tests\/(unit|integ)\/.*\.(bats|bash)$/) f = ""
        next
      }
      /^\+/ && f != "" && !(f in out) {
        s = substr($0, 2)
        while (match(s, /[A-Za-z0-9_:.-]+/)) {
          t = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
          if (t in N) { out[f]; print f; break }
        }
      }'
}

# test_pick_trace <changed paths> <map>: what the trace map says of the change, for pick.sh. Each
# changed file of the scope span() reads must be changed only inside functions (_test_pick_touched),
# each such function must be in the map, and so must each function that changed since the map (its
# sum differs) and names one the change reaches, which joins them; a changed top-level line that
# names one, a scope file span() cannot read at HEAD, or a function the map lacks leaves the whole
# change to the read above. Sets _TEST_PICK_TRACE_WHY, empty when the map speaks for the change, else
# why not; then _TEST_PICK_TRACE_REST (the change less those files: the read above judges it for
# every test), _TEST_PICK_TRACE_HIT (the tests whose run called a function the change reaches),
# _TEST_PICK_TRACE_STALE (the tests the map cannot speak for: changed since the trace, new, never
# traced, or marked by the map, which the read above judges against the whole change) and
# _TEST_PICK_TRACE_NAMED (one ERE for the ways a test names a changed file, _test_pick_trace_names: a
# test that names one reads or sources it, which no trace shows), _TEST_PICK_TRACE_COVERED (those files,
# one a line), _TEST_PICK_TRACE_SHA (the map's commit) and _TEST_PICK_TRACE_SINCE (the files outside the
# scope that changed from the map's commit to the base and name a function the change reaches or a traced
# tool, _test_pick_trace_since: pick.sh judges the tests that run them as it does a stale one). A map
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
