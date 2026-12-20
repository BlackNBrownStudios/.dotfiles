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

# The shared harness, what every test loads: sandbox.bash, suite_home.bash (each tier's setup_suite sources
# it), the trace hook run-bats.sh hands every bash, vendor, the basic fixture sandbox_init seeds, the
# Makefile and run-bats.sh. A change to it picks every file, and pick.sh runs the whole tier for it. Any
# other file under tests/helpers picks what it reaches (_test_pick_helpers). Why: all of tests/helpers
# counted, so a stub or a helper four files load ran the whole unit tier, 13 of 119 wide PR runs on
# 2026-12-17 (ar-10251).
TEST_PICK_HARNESS_RE='^tests/(helpers/(sandbox|suite_home)\.bash$|helpers/fn-trace/|vendor/|fixtures/basic/|Makefile$|run-bats\.sh$)'
# The files a stub's caller can be, with an extensionless script that has a shebang: a test runs a script, a
# tool's lib or a built binary that runs the stub.
_TEST_PICK_CODE_RE='\.(sh|bash|zsh|py|pl|lua|rb|js|mjs|ts|rs)$'

# _test_pick_helpers <changed paths>: what a change to a file under tests/helpers outside the shared
# harness reaches, built once per list.
#   _TEST_PICK_HELPER_RE: a test's code that names a changed helper as `helpers/<path>` (`load '../helpers/panel'`,
#     `cp "$TESTS_DIR/helpers/stubs/gh"`), or names a helper whose code names one by its basename (hypr.bash runs
#     hypr-lua-dump.lua).
#   _TEST_PICK_STUB_RE: a changed stub's name (tests/helpers/stubs/<name>, which sandbox_stubs puts first on every
#     sandbox's PATH) or a helper function whose body names it, to any depth (ss_answer, ss_stub, schedules-sync):
#     a test whose code runs, stubs or names one.
#   _TEST_PICK_STUBS: the changed stubs' names, one a line.
#   _TEST_PICK_STUB_CALLERS: the tracked code outside tests/ that names a changed stub: a test that runs one runs
#     the stub, so _test_pick_expand counts each as changed, a lib or entry as a change to the functions that
#     name it (_test_pick_naming), and pick.sh hands the crate sources among them to fronts.
#   _TEST_PICK_HELPER_FULL: 1 when the shared harness names a changed helper other than a stub in its code, or
#     when uncomment does not run (agent-core not built, or older): every helper would read as empty and pick nothing.
_test_pick_helpers() {
  [ "${_TEST_PICK_HELPERS_FOR-}" = "$1" ] && return 0
  _TEST_PICK_HELPERS_FOR=$1 _TEST_PICK_HELPER_RE= _TEST_PICK_STUB_RE= _TEST_PICK_STUB_CALLERS= _TEST_PICK_HELPER_FULL=
  uncomment </dev/null >/dev/null || { _TEST_PICK_HELPER_FULL=1; return 0; }
  local helpers stubs h f re rels
  helpers="$(grep -E '^tests/helpers/' <<<"$1" | grep -vE "$TEST_PICK_HARNESS_RE|^tests/helpers/stubs/" || true)"
  stubs="$(sed -n 's#^tests/helpers/stubs/\([^/]*\)$#\1#p' <<<"$1")"
  _TEST_PICK_STUBS=$stubs
  if [ -n "$helpers" ]; then
    re="$(sed 's#.*/##' <<<"$helpers" | _test_pick_word_re .)"
    rels="$helpers"
    for f in $(git -C "$_TEST_PICK_REPO" ls-files 'tests/helpers/*.bash' 2>/dev/null); do
      grep -qxF "$f" <<<"$helpers" && continue
      grep -qE "$re" <<<"$(uncomment <"$_TEST_PICK_REPO/$f")" || continue
      if grep -qE "$TEST_PICK_HARNESS_RE" <<<"$f"; then _TEST_PICK_HELPER_FULL=1; else rels+=$'\n'$f; fi
    done
    _TEST_PICK_HELPER_RE="$(sed -E 's#^tests/##; s#\.bash$##' <<<"$rels" | sort -u |
      awk '{gsub(/[][\\.*^$+?(){}|]/, "\\\\&"); o=o (o==""?"":"|") $0} END {if (o!="") printf "(%s)(\\.bash)?($|[^A-Za-z0-9._-])", o}')"
  fi
  [ -n "$stubs" ] || return 0
  # A helper function whose body names a stub, or an alias found so far, is an alias too, to a fixed point.
  _TEST_PICK_STUB_RE="$({ printf '%s\n' "$stubs"
    for h in $(git -C "$_TEST_PICK_REPO" ls-files 'tests/helpers/*.bash' 2>/dev/null); do uncomment <"$_TEST_PICK_REPO/$h"; done |
      PICK_STUBS=$stubs awk '
        function bounded(s, w,   k, b, a) {
          while ((k = index(s, w)) > 0) {
            b = substr(s, k - 1, 1); a = substr(s, k + length(w), 1)
            if ((k == 1 || b !~ /[A-Za-z0-9._-]/) && a !~ /[A-Za-z0-9._-]/) return 1
            s = substr(s, k + length(w))
          }
          return 0
        }
        BEGIN { n = split(ENVIRON["PICK_STUBS"], s, "\n"); for (i = 1; i <= n; i++) if (s[i] != "") w[s[i]] }
        fn == "" && match($0, /^(function[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)/) {
          fn = substr($0, RSTART, RLENGTH); sub(/^function[[:space:]]+/, "", fn); sub(/[[:space:]]*\(\)$/, "", fn)
          body[fn] = substr($0, RSTART + RLENGTH)
          if (gsub(/\{/, "{", $0) == gsub(/\}/, "}", $0)) fn = ""
          next
        }
        fn != "" { body[fn] = body[fn] "\n" $0; if ($0 ~ /^\}/) fn = "" }
        END {
          do { ch = 0; for (f in body) if (!(f in w)) for (x in w) if (bounded(body[f], x)) { w[f]; ch = 1; break } } while (ch)
          for (x in w) print x
        }'; } | _test_pick_word_re .)"
  # The callers: a word the code names with no `.` or name character either side, outside a comment
  # where the language's comments are `#`.
  re="$(_test_pick_word_re . <<<"$stubs")"
  _TEST_PICK_STUB_CALLERS="$(git -C "$_TEST_PICK_REPO" grep -lIE "$re" -- . ':!tests/' 2>/dev/null | while read -r f; do
    case $f in *.rs | *.js | *.mjs | *.ts) echo "$f" && continue ;; esac
    grep -qE "$_TEST_PICK_CODE_RE" <<<"$f" || { [[ ${f##*/} != *.* ]] && [ "$(head -c 2 "$_TEST_PICK_REPO/$f")" = '#!' ]; } || continue
    grep -qE "$re" <<<"$(uncomment <"$_TEST_PICK_REPO/$f")" && echo "$f"
  done)" || true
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
_test_pick_depth() { _test_pick_joined || return; pick_core depth "$_TEST_PICK_REPO" "$_TEST_PICK_HOT" "$1" <<<"$_TEST_PICK_JOINED"; }

# _test_pick_expand <changed paths>: the list with the scripts that source a changed .sh file (a
# lib, wherever it sits) added, to any depth (a lib that sources a lib), plus each .local/bin link
# to a tool's entry point among them: a test names release-state, not store-auth.sh, so a change to
# .local/lib/store-auth.sh picked none of store_sales, release_state or store_reviews (ar-2508), and
# a change to .local/src/agent-run/lib/role.sh picked no agent_run test (ar-6689). A source line
# is an uncommented `. <path>` or `source <path>` that names the lib (agent_core::pick::graph::Repo::resolve), or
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
_test_pick_bash_entry() { [ -f "$_TEST_PICK_REPO/$1" ] && grep -qE '^#!.*(bash|[/ ]sh)([[:space:]]|$)' <<<"$(head -n 1 "$_TEST_PICK_REPO/$1")"; }
# More files than this source a lib, and a change to it is followed one file out (see _test_pick_close).
_TEST_PICK_HOT=${_TEST_PICK_HOT:-40} # mechanism: the fan-out past which a full call closure picks most of the tier, set by measuring it
# A line that sources a file: `. <path>`, `source <path>` or `lazy_lib <paths>` (a stub that sources each on first
# call), after a command separator. Why: #5967 made bash agent-queue load its verb libs through lazy_lib, and
# #6143's change to it picked no phase_close.bats (ar-10305). That bash is gone (P94); a cleanup item retires the form. The source graph's own reading of it is agent_core::pick::graph::sources.
_TEST_PICK_SOURCE_RE='(^|[[:space:];&|({])(\.|source|lazy_lib)[[:space:]]'
_test_pick_expand() {
  [ -n "${_TEST_PICK_EXT_FOR+x}" ] && [ "$_TEST_PICK_EXT_FOR" = "${TEST_PICK_BASE-}:$1" ] && return 0
  _TEST_PICK_EXT_FOR="${TEST_PICK_BASE-}:$1" _TEST_PICK_EXT="$1" _TEST_PICK_COND_WORDS="" _TEST_PICK_CALLS="" _TEST_PICK_OWN=""
  _TEST_PICK_LIBS="" _TEST_PICK_VERB_ENT="" _TEST_PICK_VERB_NAMES="" _TEST_PICK_VERB_PARENTS="" _TEST_PICK_VERB_NO="" _TEST_PICK_VERB_GUARD="" _TEST_PICK_VERB_CHG=""
  local pkg l names orig=$1 top="" whole="" funcs="" touched="" deps scope depth close="" reached hit="" miss="" entries="" quiet=""
  _test_pick_with_callers "$1" && set -- "$_TEST_PICK_EXT" && pkg="$(_test_pick_pkg_entries "$1")"
  [ -z "$pkg" ] || _TEST_PICK_EXT="$(printf '%s\n%s\n%s\n' "$_TEST_PICK_EXT" "$pkg" "$(_test_pick_links "$pkg")" | grep -v '^$' | sort -u)"
  while read -r l; do
    [ -n "$l" ] || continue
    case $l in *.sh) ;; *) _test_pick_bash_entry "$l" || continue ;; esac
    names="$(_test_pick_lib_names "$l" "$orig")" || { whole+=$l$'\n' && continue; }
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
  _test_pick_joined || :
  _TEST_PICK_LIBS="$(while read -r l; do
    # Not grep -q: it would stop reading, and under pipefail the writer's SIGPIPE fails the pipe.
    [ -n "$l" ] && _test_pick_sourcers "$l" | grep -v '^tests/' >/dev/null && echo "$l"
  done <<<"$_TEST_PICK_LIBS" || true)"
  if [ -n "$touched" ]; then
    # The calls close over the files that can share a process with a touched function: the changed
    # libs, the libs that source one, and every file those source (fleet-dispatch sources pass.sh and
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
_test_pick_fanout() { _test_pick_joined || return; pick_core fanout "$_TEST_PICK_REPO" "$1" <<<"$_TEST_PICK_JOINED"; }

# _test_pick_sourced <files>: the tracked .sh files an uncommented source line of one of <files>
# names (agent_core::pick::graph::Repo::resolve), and the ones those name, to any depth (a function of a file two
# sources away still shares the process). Limit: a file sourced through a variable name or a glob
# is not seen.
_test_pick_sourced() { pick_core sourced "$_TEST_PICK_REPO" "$1"; }

# _test_pick_sourcers <lib paths, one a line>: the tracked files with an uncommented `. <path>` or
# `source <path>` line that names one of them (agent_core::pick::graph::Repo::resolve), its basename bounded by a
# non-name character on both sides, or with an assignment that names one, `VAR="${VAR:-<path>}"`,
# and a source line of a variable, `. "$VAR"`: mkt and project-timeline source project-name.sh
# that way, event-catalogue through a second variable, and a test hands them the lib through VAR
# (_test_pick_unpoint).
_test_pick_sourcers() { _test_pick_joined || return; pick_core sourcers "$_TEST_PICK_REPO" "$1" <<<"$_TEST_PICK_JOINED"; }

# _test_pick_joined: sets _TEST_PICK_JOINED, once, to `<file>:0:<line>` for each source line (agent_core::pick::graph::srclines)
# of the tracked files that continue one with `\` or name a `{a,b}.sh` group, which a grep of a lib's basename cannot
# find. A caller that runs _test_pick_sourcers in a loop of subshells calls it first, so the read runs once.
# Status non-zero, and nothing set, when agent-core cannot read it: tests/pick.sh then runs the whole tier, as an
# empty list would read every lib as sourced by no file and pick none of its sourcers' tests.
_test_pick_joined() {
  [ -z "${_TEST_PICK_JOINED+x}" ] || return 0
  local j
  j="$(pick_core joined "$_TEST_PICK_REPO")" || return
  _TEST_PICK_JOINED=$j
}

# _test_pick_touched <lib>: the functions the change from $TEST_PICK_BASE to HEAD touches in <lib>,
# one a line, none when every changed line is a comment or blank, or one whose lines differ only in
# their trailing comments from the lines they replace (ar-8506: ae1b7e915 reworded the comment of one
# default in the fleet-dispatch entry, which picked 178 unit files). Status 1, the whole lib, when a
# changed line is top-level code (an assignment, a default, a source line), when the diff cannot be
# read (no base: fleet-bench's hold check; a lib added, deleted or emptied; a path the base..HEAD
# diff does not cover, as a PICK_CHANGED list), or when span() cannot read either side.
_test_pick_touched() { pick_core touched "$_TEST_PICK_REPO" "${TEST_PICK_BASE-}" "$1"; }

# _test_pick_with_callers <changed>: sets _TEST_PICK_EXT to <changed> plus the scripts that call a
# changed stub (_test_pick_helpers): a stub's caller counts as changed.
_test_pick_with_callers() {
  _test_pick_helpers "$1"
  _TEST_PICK_EXT="$(printf '%s\n%s\n' "$1" "$_TEST_PICK_STUB_CALLERS" | grep -v '^$' | sort -u)" || true
}

# _test_pick_lib_names <lib> <changed as given>: the touched function names of <lib>, one a line: its own
# diff's (_test_pick_touched) when the change lists it, and, for a stub's caller, each function that names
# the stub (_test_pick_naming); a file in both lists gets both sets. Status 1 when either reads the whole file.
_test_pick_lib_names() {
  local names="" more=""
  if grep -qxF "$1" <<<"$2" && ! names="$(_test_pick_touched "$1")"; then return 1; fi
  if grep -qxF "$1" <<<"$_TEST_PICK_STUB_CALLERS"; then more="$(_test_pick_naming "$1")" || return 1; fi
  printf '%s\n%s\n' "$names" "$more" | grep -v '^$' | sort -u || true
}

# _test_pick_naming <file>: the functions of <file> whose code names a changed stub (_TEST_PICK_STUBS), one a
# line, as _test_pick_touched prints a diff's: a stub's change is a change to each function that runs it.
# A name the line carries as data (code(): an echo's sentence) runs nothing. Status 1, the whole file, when
# a top-level line names one or span() cannot read the file.
_test_pick_naming() { pick_core naming "$_TEST_PICK_STUBS" "$_TEST_PICK_REPO/$1"; }

# _test_pick_calls: status 0 when the text on stdin calls a function of _TEST_PICK_CALLS (one a line).
# A word the line only carries as data (code(): a JSON string, a multi-word quote, a hyphenated
# command's arguments) calls nothing. Why: ar-10059, the test text was read raw, so a test that
# asserts '{"gate":""}' called gate for a change to fleet-dispatch.
_test_pick_calls() { [ -n "$_TEST_PICK_CALLS" ] && { pick_core calls "$_TEST_PICK_CALLS" || [ "$?" -ne 1 ]; }; }

# _test_pick_close <touched names> <files> [<changed libs> [<depth>]]: the touched names closed over
# calls through the function bodies of <files>. Prints `N <name>` for each touched name a test can
# call, `R <file>` for each file with code that calls a touched name it can see, and `F <file>` for
# each whose top-level code does. A name is visible only to the files that share a process with its
# file (agent_core::pick::graph::Repo::edges), so two tools' `main` are two functions; a word in a trailing comment is not
# a call, nor one a line carries as data (code(): a multi-word quote, a single-quoted program no shell
# runs, the names after local or read, a hyphenated command's arguments, a case label). <depth> is
# how many files out a call is followed (default no limit). Limit: a name held in a variable set
# elsewhere, or built for eval, is not seen, nor one run from a multi-word string (`c="f -x"; $c`) or
# handed to a hyphenated wrapper (`with-lock f`); the tree had neither at ar-9354. Why: ar-8039 (a one-function change to origin-repo.sh
# picked 235 of 363 unit files); ar-9354 (jq comments and strings that said `gate` tied most
# fleet-dispatch functions to it).
_test_pick_close() { pick_core close "$_TEST_PICK_REPO" "$1" "$2" "${3-}" "${4-99}"; }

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
# entry, or it loads, names or runs a changed helper or stub (_test_pick_helpers); a change to the
# shared harness (TEST_PICK_HARNESS_RE) picks every file.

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

# _test_pick_shared <changed>: succeeds when the change touches the shared harness every test loads
# (TEST_PICK_HARNESS_RE) or a helper a file of it names (_TEST_PICK_HELPER_FULL).
_test_pick_shared() {
  grep -qE "$TEST_PICK_HARNESS_RE" <<<"$1" && return 0
  _test_pick_helpers "$1"
  [ -n "$_TEST_PICK_HELPER_FULL" ]
}

# _test_pick_helper_hit <test code>: succeeds when the test's code loads or names a changed helper, or
# runs, stubs or reaches through a helper function a changed stub (_test_pick_helpers).
_test_pick_helper_hit() {
  [ -n "$_TEST_PICK_HELPER_RE" ] && grep -qE "$_TEST_PICK_HELPER_RE" <<<"$1" && return 0
  [ -n "$_TEST_PICK_STUB_RE" ] && grep -qE "$_TEST_PICK_STUB_RE" <<<"$1"
}

# _test_pick_own <test path>: succeeds for a test under tests/<tier>/<tool>/ of a tool whose own lib
# reached a touched name of a lib many files source (_TEST_PICK_OWN).
_test_pick_own() {
  [ -n "$_TEST_PICK_OWN" ] && grep -qxF "$(sed -nE 's#^tests/[^/]+/([^/]+)/[^/]*$#\1#p' <<<"$1")" <<<"$_TEST_PICK_OWN"
}

test_picked() {
  _test_pick_shared "$1" && return 0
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
  # x` against the test's own directory, as x.bash and then x. A helper (../helpers) is
  # matched by _TEST_PICK_HELPER_RE below.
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
  code="$(uncomment <<<"$text")" || return 0 # one that does not run (agent-core not built, or older) picks: over-read
  if [ -n "$_TEST_PICK_ALIAS_RE" ]; then
    while read -r var ref; do
      code+=$'\n'"\$REPO_ROOT/$ref" text+=$'\n'"\$REPO_ROOT/$ref"
    done < <(grep -oE "$_TEST_PICK_ALIAS_RE" <<<"$code" | sed -E 's/^\$\{?([A-Za-z0-9_]+).*/\1/' | sort -u |
      awk 'NR==FNR {u[$1]; next} ($1 in u)' - <(printf '%s\n' "$_TEST_PICK_ALIASES"))
  fi
  _test_pick_names "$1"
  { _test_pick_helper_hit "$code" || _test_pick_hop_hit "$code"; } && return 0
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
