#!/usr/bin/env bats
# dotfiles-autopull installs the binaries CI built for a commit (agent-core bins), and a machine whose machine.env says
# DOTFILES_COMPILE=no never runs cargo: on 2026-12-30 each merge had the workstation compile what CI had just built.

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# inputs: origin's main lists f as a file the Rust reads, so each merge of f is another deploy build
inputs() { add_upstream pub tests/deploy-key-paths.txt 'input f'; }

# ci_built <bin>: gh has CI's deploy build of origin's main, holding <bin>, from run 7 of the merge queue
ci_built() {
  local key
  key=$("$BATS_TEST_DIRNAME/../../.local/bin/agent-core" bins deploy-key "$SANDBOX/pub-up" HEAD)
  rm -rf "$SANDBOX/artifact" && mkdir -p "$SANDBOX/artifact/deploy-bin-$key"
  printf '#!/bin/sh\necho "CI %s"\n' "$1" >"$SANDBOX/artifact/deploy-bin-$key/$1"
}

# ci_run <head branch> <head repository id> [commit]: the run gh's artifacts came from, of f's first commit by default
ci_run() {
  jq -n --arg b "$1" --argjson r "$2" --arg c "${3:-$(git -C "$SANDBOX/pub-up" rev-list --max-parents=0 HEAD)}" '{artifacts: [{expired: false, workflow_run: {id: 7, head_sha: $c, repository_id: 1, head_repository_id: $r, head_branch: $b}}]}' >"$SANDBOX/artifacts.json"
}

setup_gh() {
  export SANDBOX # the stub reads it
  ci_run gh-readonly-queue/main/pr-1-abc 1
  cat >"$SANDBOX/bin/gh" <<'STUB'
#!/bin/bash
printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case "$*" in
  'api repos/'*'/actions/artifacts?name=deploy-bin-'*)
    name=${2#*name=} name=${name%%&*}
    [ ! -d "$SANDBOX/artifact/$name" ] || jq -r "$4" "$SANDBOX/artifacts.json" ;;
  'api repos/'*'/actions/workflows/main-bins.yml/runs'*)
    [ ! -f "$SANDBOX/runs.json" ] || jq -r "$4" "$SANDBOX/runs.json" ;;
  'api repos/'*'/actions/runs/8 '*)
    # CI's run 8 is open until the test writes to its fifo
    read -r _ <"$SANDBOX/run8" && echo 'completed https://github.test/runs/8 success' ;;
  'run download 7 '*)
    while [ $# -gt 0 ]; do case $1 in -n) name=$2 ;; -D) dir=$2 ;; esac; shift; done
    mkdir -p "$dir" && cp "$SANDBOX/artifact/$name"/* "$dir/" ;;
  'api repos/'*'/actions/workflows/main-bins.yml/runs?'*)
    [ ! -f "$SANDBOX/runs.json" ] || jq -r "$4" "$SANDBOX/runs.json" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/gh"
}

compile_no() {
  export DOTFILES_MACHINE_ENV="$SANDBOX/machine.env"
  echo DOTFILES_COMPILE=no >"$DOTFILES_MACHINE_ENV"
}

@test "a pass installs CI's build of the merged commit and runs no cargo, and asks once for each build" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  merge pub v2
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  # a later commit with the same Rust takes the kept build: gh is not asked
  : >"$NOTES_FIXTURE/calls.log"
  add_upstream pub other x
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$PUB/other")" x
  run grep -E '^(cargo|gh (api|run)) ' "$NOTES_FIXTURE/calls.log"
  refute_output
}

@test "with DOTFILES_COMPILE=no and no build yet the checkout stays on its old head, and moves once CI has one" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp "main stays at [0-9a-f]{8} until CI's build of [0-9a-f]{8} can be installed \\(CI has no build of it yet\\)\$"
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
}

@test "with DOTFILES_COMPILE=no a held checkout moves once CI's open run publishes its build, with no landing or shell between" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  # CI's run 8 of main-bins.yml is still building origin's main
  jq -n --arg c "$(git -C "$SANDBOX/pub-up" rev-parse HEAD)" '{workflow_runs: [{id: 8, status: "in_progress", head_sha: $c,
    head_branch: "gh-readonly-queue/main/pr-2-abc", repository: {id: 1}, head_repository: {id: 1}}]}' >"$SANDBOX/runs.json"
  mkfifo "$SANDBOX/run8"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp "main stays at [0-9a-f]{8} until CI's build of [0-9a-f]{8} can be installed \\(CI has no build of it yet\\); a pass runs when CI's run 8 ends\$"
  assert_equal "$(cat "$PUB/f")" v1
  # the run publishes its build and ends; nothing else runs a pass
  ci_built agent-queue
  timeout 60 bash -c 'echo done >"$1"' _ "$SANDBOX/run8"
  # The waiter and the pass it requests hold bg.lock shared until they end, so taking it exclusive awaits them with no timer.
  timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
}

# NEGATIVE CONTROL of the hold: a machine that compiles builds it and moves
@test "a machine that compiles builds with cargo what CI has not built, and moves" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v2
  # the log says why it was not CI's
  run grep -rhF 'cargo builds agent-queue at' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'CI has no build of it yet'
}

# ci_open <commit> [head branch] [head repository id]: main-bins.yml's run of <commit> on main is still in progress
ci_open() {
  jq -n --arg c "$1" --arg b "${2:-main}" --argjson r "${3:-1}" '{workflow_runs: [{id: 9, status: "in_progress", head_sha: $c, head_branch: $b, repository: {id: 1}, head_repository: {id: $r}}]}' >"$SANDBOX/runs.json"
}

@test "a machine that compiles runs no cargo while CI's run of the commit is building it, holds the checkout, and moves once the build is there" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  ci_open "$(head_of "$SANDBOX/pub-up")"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial "not updated to $(head_of "$SANDBOX/pub-up" | cut -c1-8) yet, the binary on disk stays: CI's run 9 is still building it"
  assert_line --regexp "main stays at [0-9a-f]{8} until CI's build of [0-9a-f]{8} can be installed \\(CI's run 9 is still building it\\); a pass runs when CI's run 9 ends\$"
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
}

# NEGATIVE CONTROL of the wait: an open run of another commit, or a fork's, holds nothing
@test "a machine that compiles builds with cargo when the open run is of another commit or a fork's main" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  ci_open "$(head_of "$SANDBOX/pub-up")" main 2
  run "$PULL" --now "$PUB"
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v2
  merge pub v3
  ci_open "$(git -C "$SANDBOX/pub-up" rev-parse HEAD^)"
  run "$PULL" --now "$PUB"
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v3
}

# ci_done <commit> <conclusion>: main-bins.yml's run 9 of <commit> on main ended with <conclusion>
ci_done() {
  jq -n --arg c "$1" --arg e "$2" '{workflow_runs: [{id: 9, status: "completed", conclusion: $e, head_sha: $c, head_branch: "main", repository: {id: 1}, head_repository: {id: 1}}]}' >"$SANDBOX/runs.json"
}

@test "a staged build that fails where CI's run of the head failed too holds the checkout, so its bash never runs against the old binaries, and a head that builds moves it (ar-13044)" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.fail"
  inputs
  setup_gh
  merge pub v2
  ci_done "$(head_of "$SANDBOX/pub-up")" failure
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of agent-queue failed (exit 101), the binary on disk stays'
  assert_line --regexp "^~/\\.dotfiles: [0-9a-f]{8} does not build \\(agent-queue\\), here or on CI \\(CI's run 9 failed to build it\\), so main stays at [0-9a-f]{8} until a head that builds\$"
  assert_equal "$(cat "$PUB/f")" v1
  # the fix lands: its head builds, so the checkout moves with its binary
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v3
}

# NEGATIVE CONTROL of that hold: CI built the head, so the failure is this host's and the checkout still moves
@test "a staged build that fails where CI's run of the head succeeded still moves, so a breakage on one host cannot pin it" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.fail"
  inputs
  setup_gh
  merge pub v2
  ci_done "$(head_of "$SANDBOX/pub-up")" success
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of agent-queue failed (exit 101), the binary on disk stays'
  assert_equal "$(cat "$PUB/f")" v2
}

@test "an artifact by the right name from a pull request's run, or a fork's branch named main, or a queue run thrown out, is not installed" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built agent-queue
  ci_run fix/x 1
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  ci_run main 2
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  # a queue run of a pull request that never reached main
  ci_run gh-readonly-queue/main/pr-2-abc 1 "$(git -C "$PUB" commit-tree -m thrown-out 'HEAD^{tree}')"
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^gh run download ' "$NOTES_FIXTURE/calls.log"
}

@test "CI's build in place of cargo's drops cargo's stamp, so a return to the old Rust is built again" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  "$PULL" --now "$PUB"
  merge pub v3
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_line '~: rebuilt agent-queue (cargo build --release)'
}

@test "CI's build of an after tool leaves the stamp of its key, so a served crate CI installed reads current (ar-12390)" {
  rust_tool hub hub 500
  inputs
  setup_gh
  merge pub v2
  ci_built hub
  run "$PULL" --now "$PUB"
  assert_success
  assert_line "~: installed hub (CI's build)"
  run cat "$(build_dir)/after/target/.local/src/built-key.hub"
  assert_output --regexp '^[^ ]+ hub$'
}

@test "CI's build of one member drops only that member's stamp, so a later pass at the same Rust compiles no other" {
  rust_tool fleet agent-queue 500 front
  rust_tool zed zq 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  ci_built zq
  run "$PULL" --now "$PUB"
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line "~: installed zq (CI's build)"
  assert [ -s "$(build_dir)/target/.local/src/built-key.fleet" ]
  run cat "$(build_dir)/target/.local/src/built-key.zed"
  assert_output --regexp '^[^ ]+ zq$'
  : >"$NOTES_FIXTURE/calls.log"
  add_upstream pub other x
  run "$PULL" --now "$PUB"
  assert_success
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
}

# no_load <ldd line>: ldd here answers it for CI's build
no_load() {
  printf '#!/bin/sh\ncat <<"E"\n%s\nE\n' "$1" >"$SANDBOX/bin/ldd"
  chmod +x "$SANDBOX/bin/ldd"
}

@test "a build that does not load here is not installed or downloaded again, and is once what it lacks is there" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built agent-queue
  no_load "agent-queue: /usr/lib/libc.so.6: version \`GLIBC_2.99' not found (required by agent-queue)"
  run "$PULL" --now "$PUB"
  assert_line --partial "CI's build does not load on this machine: GLIBC_2.99' not found"
  assert_equal "$(cat "$PUB/f")" v1
  : >"$NOTES_FIXTURE/calls.log"
  no_load '        libssl.so.3 => not found'
  run "$PULL" --now "$PUB"
  assert_line --partial "CI's build does not load on this machine: libssl.so.3 => not found"
  no_load '        libssl.so.3 => /usr/lib/libssl.so.3 (0x00007f)'
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run ! grep -q '^gh run download ' "$NOTES_FIXTURE/calls.log"
}

@test "with DOTFILES_COMPILE=no a build that lacks a staged tool holds the checkout and names the tool" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built other-tool
  run "$PULL" --now "$PUB"
  assert_line --regexp "main stays at .* \\(CI's build has no agent-queue\\)\$"
  assert_equal "$(cat "$PUB/f")" v1
}

# broken_setup [compile_no]: origin's main is a merge ahead, and this host's agent-core is broken
broken_setup() {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  [ "${1:-}" != no ] || compile_no
  merge pub v2
  broken_core
}

@test "with DOTFILES_COMPILE=no and a broken agent-core the checkout stays on its old head and runs no cargo (code review, ar-12987)" {
  broken_setup no
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp "no agent-core here can run a build or say whether CI's build of [0-9a-f]{8} is installable"
  # The hold files no pass of its own, so awaiting the detached ones (bg.lock shared until each ends) leaves v1.
  timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
}

@test "with DOTFILES_COMPILE=no a broken agent-core is replaced by the build tree's, with no cargo (code review, ar-12987)" {
  broken_setup no
  ci_built agent-queue
  mkdir -p "$(build_dir)/target/.local/src/release"
  cp "$SANDBOX/src/target/release/agent-core" "$(build_dir)/target/.local/src/release/agent-core"
  run "$PULL" --now "$PUB"
  assert_success
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a broken agent-core on a host that compiles holds nothing: the checkout moves (code review, ar-12987)" {
  broken_setup
  run "$PULL" --now "$PUB"
  refute_output --partial 'no agent-core here can run a build'
  assert_equal "$(cat "$PUB/f")" v2
}

# links_change <kind>: the merge ahead of a broken_setup host adds a tool link, or deletes a tool's bash entry
links_change() {
  local up="$SANDBOX/pub-up"
  case $1 in
    link) ln -s ../src/target/release/newt "$up/.local/bin/newt" ;;
    entry) git -C "$up" rm -q .local/src/agent-queue/agent-queue ;;
  esac
  git -C "$up" add -A .local && git -C "$up" commit -qm "$1" && git -C "$up" push -q origin HEAD:main
}

@test "a move that changes tool links or bash entries is held when no agent-core can say what it would lose (ar-12987)" {
  local kind up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/agent-queue" && echo 'echo q' >"$up/.local/src/agent-queue/agent-queue"
  broken_setup
  git -C "$PUB" pull -q --ff-only
  for kind in link entry; do
    local head; head=$(git -C "$PUB" rev-parse HEAD)
    links_change "$kind"
    run "$PULL" --now "$PUB"
    assert_success
    assert_line --regexp 'main stays at [0-9a-f]{8}: [0-9a-f]{8} changes tool links or bash entries, and no agent-core here can say'
    assert_equal "$(git -C "$PUB" rev-parse HEAD)" "$head"
    git -C "$PUB" pull -q --ff-only
  done
}

@test "machine_compiles follows compiles_here: only an x86_64 Linux machine with DOTFILES_COMPILE=no and no --build compiles nothing (ar-12987)" {
  compile_no
  . "$REPO_ROOT/.local/lib/machine-role.sh"
  uname() { echo "$HOST_KIND"; }
  HOST_KIND='Linux x86_64'
  run ! machine_compiles
  DOTFILES_AUTOPULL_BUILD_NAMES=agent-queue machine_compiles
  HOST_KIND='Darwin arm64' machine_compiles
  HOST_KIND='Linux aarch64' machine_compiles
  echo DOTFILES_COMPILE=yes >"$DOTFILES_MACHINE_ENV"
  machine_compiles
}

@test "a merge that changes the build's key is found by its new key, so a machine that waits for CI moves onto it" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  local key
  key=$("$BATS_TEST_DIRNAME/../../.local/bin/agent-core" bins deploy-key "$SANDBOX/pub-up" HEAD)
  rm -rf "$SANDBOX/artifact" && mkdir -p "$SANDBOX/artifact/deploy-bin-$key"
  printf '#!/bin/sh\necho CI\n' >"$SANDBOX/artifact/deploy-bin-$key/agent-queue"
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a gh that fails is named, not taken for a build CI has not made" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  printf '#!/bin/sh\nexit 4\n' >"$SANDBOX/bin/gh"
  run "$PULL" --now "$PUB"
  assert_line --partial "(gh could not list CI's builds, exit 4)"
  assert_equal "$(cat "$PUB/f")" v1
}

# ci_place <class> <state> <bin>...: `agent-core bins ci-place` for origin's main, in a build dir of its own. The key and the
# kept copy's dir are the verb's own.
ci_place() {
  local class=$1 state=$2
  shift 2
  DOTFILES_AUTOPULL_BUILD_DIR="$SANDBOX/build" "$BATS_TEST_DIRNAME/../../.local/bin/agent-core" bins ci-place "$SANDBOX/pub-up" \
    "$(git -C "$SANDBOX/pub-up" rev-parse HEAD)" "$class" "$state" "$SANDBOX/into" "$SANDBOX/stamp" k '' "$@"
}

# ci_have <bin>...: succeeds when ci_place put CI's build in place, else prints the why
ci_have() {
  local act msg
  IFS=$'\t' read -r act msg _ < <(ci_place staged '' "$@")
  [ "$act" = installed ] || { echo "${msg##*: }"; return 1; }
}
ci_key() { "$BATS_TEST_DIRNAME/../../.local/bin/agent-core" bins deploy-key "$SANDBOX/pub-up" HEAD; }

# gh_refuses <stderr line>: gh counts the call, refuses it with that line and exits 75
gh_refuses() {
  printf '%s\n' "$1" >"$SANDBOX/refusal"
  printf '#!/bin/sh\necho "gh $*" >>"$NOTES_FIXTURE/calls.log"\ncat "$SANDBOX/refusal" >&2\nexit 75\n' >"$SANDBOX/bin/gh"
}

@test "a rate limit is named with its reason, and no pass asks gh again before the time gh names (ar-13249)" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  local at why ends=$(($(date +%s) + 1200))
  at=$(date -d "@$ends" +%H:%M:%S)
  why="gh could not list CI's builds, exit 75: the GitHub App's budget for acme is rate limited, backing off until $at"
  gh_refuses "gh: the GitHub App's budget for acme is rate limited, backing off until $at; dotfiles-autopull waits, since only some use your token"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial "($why)"
  # one read in the whole pass: its others wait too (gh auth token asks GitHub nothing)
  assert_equal "$(grep -cE '^gh (api|run) ' "$NOTES_FIXTURE/calls.log")" 1
  run grep -hF "$why" "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_success
  # deploy-step waits for the time --gh-held prints
  run "$PULL" --gh-held
  assert_output "$ends"
  # CI has the build and gh would answer, but the time is ahead
  setup_gh
  ci_built agent-queue
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_line --partial "($why)"
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -qE '^gh (api|run) ' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: once it has passed, the next pass asks and moves
  sed -i "s/^[0-9]*/$(date +%s)/" "$(build_dir)/ci-gh-held"
  run "$PULL" --gh-held
  assert_success
  refute_output
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a rate limit with no time is named and holds nothing" {
  inputs
  setup_gh
  gh_refuses 'gh: API rate limit exceeded for installation ID 1 (HTTP 403)'
  run ci_place staged '' agent-queue
  assert_output --partial "gh could not list CI's builds, exit 75: API rate limit exceeded for installation ID 1 (HTTP 403)"
  assert [ ! -e "$SANDBOX/build/ci-gh-held" ]
}

@test "a build another pass kept while this one waited is taken as it is, and a killed download is cleared" {
  inputs
  setup_gh
  ci_built agent-queue
  # the pass before this one left its build in place
  mkdir -p "$SANDBOX/build/ci/$(ci_key)" && echo theirs >"$SANDBOX/build/ci/$(ci_key)/agent-queue"
  chmod +x "$SANDBOX/build/ci/$(ci_key)/agent-queue"
  run ci_have agent-queue
  assert_success
  assert_equal "$(cat "$SANDBOX/build/ci/$(ci_key)/agent-queue")" theirs
  run ! grep -q '^gh run download ' "$NOTES_FIXTURE/calls.log"
  # with none there it downloads: what a killed download left goes, and of the kept builds the one used last stays
  rm -rf "$SANDBOX/build/ci/$(ci_key)" && mkdir -p "$SANDBOX/build/ci/"{used,unused,dead.new}
  touch -d '1 hour ago' "$SANDBOX/build/ci/unused"
  run ci_have agent-queue
  assert_success
  assert_equal "$(ls "$SANDBOX/build/ci" | sort)" "$(printf '%s\n' "$(ci_key)" used | sort)"
}

@test "CI's build is found once it lands: a miss is asked again by the next call" {
  inputs
  setup_gh
  run ci_have agent-queue
  assert_failure
  assert_output 'CI has no build of it yet'
  ci_built agent-queue
  run ci_have agent-queue
  assert_success
}

@test "a download its timeout kills leaves no partial zip, in TMPDIR or the build cache (ar-13492)" {
  inputs
  setup_gh
  ci_built agent-queue
  export TMPDIR="$SANDBOX/host-tmp" && mkdir -p "$TMPDIR"
  # gh's own: the zip goes to TMPDIR, and a TERM ends gh before it removes it (`timeout` then exits 124)
  cat >"$SANDBOX/bin/timeout" <<'STUB'
#!/bin/bash
shift
[[ "$*" == 'gh run download '* ]] || exec "$@"
echo partial >"$TMPDIR/gh-artifact.1.zip"
cp "$TMPDIR/gh-artifact.1.zip" "$SANDBOX/zip-written"
exit 124
STUB
  chmod +x "$SANDBOX/bin/timeout"
  run ci_have agent-queue
  assert_failure
  assert_output --partial 'did not download'
  assert [ -s "$SANDBOX/zip-written" ] # the download ran
  assert_equal "$(ls "$SANDBOX/host-tmp")" ''
  assert_equal "$(ls "$SANDBOX/build/ci")" ''
}

@test "an after crate asks CI again when an earlier crate of its round found no build, a staged one does not (ar-12463)" {
  inputs
  setup_gh
  local act msg state
  IFS=$'\t' read -r act msg state < <(ci_place staged '' agent-queue)
  assert_equal "$act" cargo
  assert_regex "$msg" 'CI has no build of it yet$'
  ci_built agent-queue
  : >"$NOTES_FIXTURE/calls.log"
  run ci_place staged "$state" agent-queue
  assert_output --regexp $'^cargo\t.*CI has no build of it yet'
  run ! grep -q '^gh ' "$NOTES_FIXTURE/calls.log"
  run ci_place after "$state" agent-queue
  assert_output --regexp $'^installed\t'
  run "$SANDBOX/into/agent-queue"
  assert_output 'CI agent-queue'
}

@test "with DOTFILES_COMPILE=no a local file a restore would clear does not let the checkout move without CI's build" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  echo v2 >"$PUB/f" # already the upstream's bytes, so the merge restores it and goes through
  local head
  head=$(head_of "$PUB")
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial "until CI's build of"
  assert_equal "$(head_of "$PUB")" "$head"
  # NEGATIVE CONTROL: with the build there it moves
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(head_of "$PUB")" "$(head_of "$SANDBOX/pub-up")"
}
