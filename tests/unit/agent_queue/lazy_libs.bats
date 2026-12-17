#!/usr/bin/env bats
# agent-queue loads most of its libs on first call (lazy_lib, lib/core.sh; ar-9957): a start defines a stub for
# each function such a lib defines, and the stub sources the file. Sourcing every lib at start was about 40 ms
# of each call. What breaks the scheme, and what these tests catch: a function a lazy lib brings with no stub
# (defined indented, or by a file it sources) that something calls before the lib is loaded, and a variable a
# lazy lib sets at load that another file reads before anything loads it.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh" AGENT_QUEUE_DIR="$HOME/.agent/queue" AQ="$REPO_ROOT/.local/src/agent-queue/agent-queue"
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  export REPO_ROOT BATS_TEST_TMPDIR
  mkdir -p "$AGENT_QUEUE_DIR"
}

# The helpers run in a bash that sourced the entry (it returns before its verb dispatch).
# stub_files: each file a stub loads, one a line. eager_files: each file the entry sources at start.
# readers: the files whose code runs before a lazy lib's own: the entry, its split libs, its eager libs.
HELPERS='
stub_files() { local f; for f in $(compgen -A function); do declare -f "$f"; done |
  sed -n "s/^ *lazy_lib_load '\''\(.*\)'\'' || return;\$/\1/p" | sort -u; }
eager_files() { local p; sed -n "s/^\. \"\(.*\)\".*/\1/p" "$AQ" | while IFS= read -r p; do eval "printf \"%s\n\" \"$p\""; done; }
readers() { printf "%s\n" "$AQ" "$SPLIT_DIR"/lib/*.sh; eager_files; }
in_files() { tr "\n" "\0" | xargs -0r grep "$@" || true; }   # in_files <grep args>: grep the files named on stdin; no match is no line
'

@test "every function a lazy lib brings is stubbed, or nothing at start calls it" {
  run bash -c "$HELPERS"'
    . "$AQ" || exit 9
    mapfile -t rs < <(readers)
    before=$(compgen -A function | sort)
    while IFS= read -r f; do . "$f"; done < <(stub_files)
    for fn in $(comm -13 <(printf "%s\n" "$before") <(compgen -A function | sort)); do
      printf "%s\n" "${rs[@]}" | in_files -lw -- "$fn" | sed "s|^|$fn called by |"
    done'
  assert_success
  assert_output ''
}

@test "no lazy lib sets a variable at load that a file running before it reads" {
  run bash -c "$HELPERS"'
    . "$AQ" || exit 9
    mapfile -t lazy < <(stub_files)
    [ "${#lazy[@]}" -gt 10 ] || { echo "only ${#lazy[@]} lazy libs found"; exit 1; }
    mapfile -t rs < <({ readers; printf "%s\n" "${lazy[@]}"; } | sort -u)
    for f in "${lazy[@]}"; do
      (
        load() { . "$1"; }   # a stub sources the file from inside a function
        before=; before=$(compgen -v | sort); load "$f"
        for v in $(comm -13 <(printf "%s\n" "$before") <(compgen -v | sort)); do
          printf "%s\n" "${rs[@]}" | grep -vxF "$f" | in_files -lE "\\\$\{?$v\b" |
            in_files -LF "/${f##*/}" | sed "s|^|$v (${f##*/}) read by |"
        done
      )
    done'
  assert_success
  assert_output ''
}

@test "a stub loads its file once, then the real functions run with their arguments" {
  run bash -c '
    . "$REPO_ROOT/.local/src/agent-queue/lib/core.sh"
    d="$BATS_TEST_TMPDIR/l i b"; mkdir -p "$d"
    printf "echo loaded >&2\nfirst() { echo \"first:\$#:\$2\"; }\nsecond() { echo second; }\n" > "$d/x.sh"
    lazy_lib "$d/x.sh"
    first a "b c"; second; first'
  assert_success
  assert_output $'loaded\nfirst:2:b c\nsecond\nfirst:0:'
}

@test "a lib that leaves its stub standing fails its call instead of calling itself forever" {
  run timeout 10 bash -c '
    . "$REPO_ROOT/.local/src/agent-queue/lib/core.sh"
    printf "return 0\nguarded() { echo real; }\n" > "$BATS_TEST_TMPDIR/g.sh"
    lazy_lib "$BATS_TEST_TMPDIR/g.sh"
    guarded'
  assert_failure 1
  assert_output --partial 'g.sh is loaded and still did not define guarded'
}
