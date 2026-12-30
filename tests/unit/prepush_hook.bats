#!/usr/bin/env bats
# .githooks/pre-push: the offline steps of tests.yml, picked by the pushed paths. Three layers:
# the hook paired with tests.yml's job list; its dispatch, over stub tools; and negative controls
# through the real lint.sh and rust.sh, each refused by the hook and the clean one let through.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)"
  HOOK="$REPO/.githooks/pre-push"
  WF="$REPO/.github/workflows/tests.yml"
  W="$BATS_TEST_TMPDIR/w"
  CALLS="$BATS_TEST_TMPDIR/calls"
  : >"$CALLS"
  export DOTFILES_MACHINE_ENV="$BATS_TEST_TMPDIR/machine.env" # no role file: a personal machine
  unset PREPUSH_CHANGED GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR
  # The hook builds in each crate's own target/, as a push does; an inherited target dir would be shared by the fixture worktrees.
  unset CARGO_TARGET_DIR
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds" # no hold in force unless a test stubs one
  # The suite HOME is a throwaway one: the toolchains are the account's (RUSTUP_HOME, CARGO_HOME; rustup proxies need both).
  export RUSTUP_HOME="${RUSTUP_HOME:-${ACCOUNT_HOME:-$HOME}/.rustup}" CARGO_HOME="${CARGO_HOME:-${ACCOUNT_HOME:-$HOME}/.cargo}"
  # The rust step's build dir and slice are fixtures (helpers/slice.bash): a slice with no limit, no user bus, no CPU pin.
  load '../helpers/slice'
  export DOTFILES_AUTOPULL_BUILD_DIR="$BATS_TEST_TMPDIR/build" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR" FLEET_CAP_DROPIN_DIR="$BATS_TEST_TMPDIR/dropins"
  slice_fixture "$BATS_TEST_TMPDIR/cg" max 0
}

# mkrepo: an empty repo with the hook, one commit, and origin/main at it.
mkrepo() {
  mkdir -p "$W/.githooks" "$W/tests/unit" "$W/.local/lib"
  cp "$HOOK" "$W/.githooks/pre-push"
  cp "$REPO/.local/lib/machine-role.sh" "$REPO/.local/lib/build-scope.sh" "$W/.local/lib/"
  git -C "$W" init -q -b main
  git -C "$W" config user.name t && git -C "$W" config user.email t@t
  printf 'x\n' >"$W/README"
  git -C "$W" add -A && git -C "$W" commit -qm init
  git -C "$W" update-ref refs/remotes/origin/main HEAD
}

# stub <tests/relative path> <body>: an executable stand-in for one of the repo's tools.
stub() {
  mkdir -p "$(dirname "$W/$1")"
  printf '#!/usr/bin/env bash\n%s\n' "$2" >"$W/$1"
  chmod +x "$W/$1"
}

# deployed <body>: a stand-in for the fleet-bench on PATH, the one the ledger step runs.
deployed() {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/usr/bin/env bash\n%s\n' "$1" >"$BATS_TEST_TMPDIR/bin/fleet-bench"
  chmod +x "$BATS_TEST_TMPDIR/bin/fleet-bench"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# stubs: every tool the hook calls, each logging its call; the callers override one.
stubs() {
  stub tests/lint-files.sh 'printf "%s\n" a.sh b.sh'
  stub tests/lint.sh 'echo "lint $*" >>"$CALLS"'
  stub tests/rust-crates.sh 'printf "%s\n" .local/src/c1 .local/src/c2'
  cp "$REPO/tests/rust-changed.sh" "$W/tests/"
  printf '.local/src/c2  .config/c2.conf\n' >"$W/tests/rust-inputs.txt"
  stub tests/rust.sh 'echo "rust CLIPPY=$CLIPPY RUST_TESTS=$RUST_TESTS $*" >>"$CALLS"'
  export CALLS
}

hook() { (cd "$W" && .githooks/pre-push </dev/null); }

@test "every job of tests.yml is placed in the hook header, run or CI only, and no stale id is" {
  jobs=$(sed -nE '/^jobs:$/,$ s/^  ([A-Za-z0-9_][A-Za-z0-9_-]*):$/\1/p' "$WF" | sort)
  placed=$(sed -nE 's/^#   (runs: *|CI only: *)//p' "$HOOK" | tr -s ' ' '\n' | grep . | sort)
  [ -n "$jobs" ] && [ -n "$placed" ]
  run diff <(echo "$jobs") <(echo "$placed")
  assert_success
}

@test "the steps the hook runs are the commands tests.yml runs" {
  grep -q 'tests/docker.sh lint' "$WF"
  grep -q 'tests/docker.sh test-rust' "$WF"
  grep -q 'tests/lint.sh --only' "$HOOK"
  grep -q 'tests/rust.sh' "$HOOK"
  grep -q 'tests/rust-changed.sh' "$HOOK"
  grep -q '\.local/bin/shape-grow --body ' "$WF"
  grep -q '\.local/bin/shape-grow --body "$body" ' "$HOOK"
}

@test "a shell-only change lints the changed shell files and runs no rust step" {
  mkrepo; stubs
  PREPUSH_CHANGED=$'a.sh\nREADME' run --separate-stderr hook
  assert_success
  run cat "$CALLS"
  assert_line "lint --only a.sh"
  refute_line --partial "rust "
}

@test "a changed crate runs fmt and clippy, never its tests" {
  mkrepo; stubs
  PREPUSH_CHANGED=.local/src/c1/main.rs run hook
  assert_success
  run cat "$CALLS"
  assert_line "rust CLIPPY=1 RUST_TESTS=0 .local/src/c1"
}

@test "the rust step builds in its turn with a job cap, and is left to CI while other builds hold every job, the slice has no room or its cap killed it (ar-11404)" {
  mkrepo; stubs
  stub tests/rust.sh 'echo "rust jobs=$CARGO_BUILD_JOBS $*" >>"$CALLS"'
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_success
  run cat "$CALLS"
  assert_output --regexp '^rust jobs=[1-9][0-9]* \.local/src/c1$'

  : >"$CALLS"
  hold_build "$DOTFILES_AUTOPULL_BUILD_DIR"
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  exec {HELD}>&-
  assert_success
  [[ "$stderr" == *"rust left to CI (other builds held the host's build jobs"* ]] || fail "$stderr"
  [ ! -s "$CALLS" ]

  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 8156
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"rust left to CI (the user slice had no room for a build"* ]] || fail "$stderr"
  [ ! -s "$CALLS" ]

  # killed at its scope's cap: nothing said of the sources; any other red still refuses
  slice_fixture "$BATS_TEST_TMPDIR/cg" max 0
  stub tests/rust.sh 'exit 137'
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"rust left to CI (killed at its scope's memory cap, exit 137)"* ]] || fail "$stderr"
  stub tests/rust.sh 'echo "clippy: c1 FAILED"; exit 1'
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"rust fmt+clippy FAILED"* && "$stderr" == *"clippy: c1 FAILED"* ]] || fail "$stderr"

  # a turn that cannot be taken says why and refuses
  rm -rf "$DOTFILES_AUTOPULL_BUILD_DIR" && : >"$DOTFILES_AUTOPULL_BUILD_DIR"
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"rust: the build's turn could not be taken (exit 1)"* ]] || fail "$stderr"
}

@test "a load hold leaves clippy to CI while fmt and lint still run, and with none clippy runs (ar-11753)" {
  mkrepo; stubs
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/agent-hold" <<'EOS'
#!/usr/bin/env bash
if [ "$*" = "list --kind load" ] && [ -n "$STUB_LOAD" ]; then printf '%s\tsince\tby\twhy\n' "$STUB_LOAD"; fi
EOS
  chmod +x "$BATS_TEST_TMPDIR/bin/agent-hold"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  STUB_LOAD=cpu PREPUSH_CHANGED=$'.local/src/c1/main.rs\na.sh' run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"rust clippy left to CI: load hold in force (cpu)"* ]]
  run cat "$CALLS"
  assert_line "lint --only a.sh"
  assert_line "rust CLIPPY=0 RUST_TESTS=0 .local/src/c1"
  refute_line --partial "CLIPPY=1"
  : >"$CALLS"
  STUB_LOAD= PREPUSH_CHANGED=.local/src/c1/main.rs run hook
  assert_success
  run cat "$CALLS"
  assert_line "rust CLIPPY=1 RUST_TESTS=0 .local/src/c1"
}

@test "a crate runs for its own files or a tests/rust-inputs.txt input, and a change outside every crate runs none" {
  mkrepo; stubs
  PREPUSH_CHANGED=.config/c2.conf run hook
  assert_success
  run cat "$CALLS"
  assert_line "rust CLIPPY=1 RUST_TESTS=0 .local/src/c2"
  : >"$CALLS"
  PREPUSH_CHANGED=$'tests/rust.sh\n.local/src/c10/main.rs' run hook
  assert_success
  ! grep -q "rust " "$CALLS"
  # A crate list that cannot be read refuses the push.
  stub tests/rust-crates.sh 'exit 1'
  PREPUSH_CHANGED=.local/src/c1/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"the changed crates cannot be listed"* ]]
}

@test "a red step refuses the push and prints its output" {
  mkrepo; stubs
  stub tests/lint.sh 'echo "a.sh: the finding"; exit 1'
  PREPUSH_CHANGED=a.sh run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"lint FAILED"* && "$stderr" == *"a.sh: the finding"* && "$stderr" == *"refused"* ]]
}

@test "ledger: a launch with no row in the private launch table refuses the push; no overlay or no scanned path skips it" {
  mkrepo; stubs
  deployed 'echo "fleet-bench $* $LEDGER_PIPELINES" >>"$CALLS"; echo "launch with no PIPELINES.md row: x"; exit 1'
  export DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  PREPUSH_CHANGED=README run --separate-stderr hook
  assert_success
  mkdir -p "$DOTFILES_PRIVATE/.config/agentctl"
  PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
  assert_success
  ! grep -q fleet-bench "$CALLS"
  : >"$DOTFILES_PRIVATE/.config/agentctl/PIPELINES.md"
  PREPUSH_CHANGED=README run --separate-stderr hook
  assert_success
  PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"ledger (launch table: $DOTFILES_PRIVATE) FAILED"* && "$stderr" == *"launch with no PIPELINES.md row: x"* ]]
  run cat "$CALLS"
  assert_line "fleet-bench ledger --unlisted $DOTFILES_PRIVATE/.config/agentctl/PIPELINES.md"
}

@test "ledger: the real scan runs the deployed build, so a worktree's stale or missing one refuses no push, and an unlisted launch still does (ar-10760)" {
  mkrepo; stubs
  deployed "exec '$REPO/.local/bin/fleet-bench' \"\$@\""
  local state
  mkdir -p "$W/.config" "$W/.local/src"
  export DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$DOTFILES_PRIVATE/.config/agentctl"
  printf '## Model calls outside agentctl-run\n\n| File | Pipeline |\n| --- | --- |\n' >"$DOTFILES_PRIVATE/.config/agentctl/PIPELINES.md"
  for state in stale missing; do
    rm -rf "$W/.local/src/target" "$W/.local/src/launch.sh"
    [ "$state" = missing ] || stub .local/src/target/release/fleet-bench 'echo "unknown verb: $*" >&2; exit 2'
    PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
    assert_success
    [[ "$stderr" == *"ledger (launch table: $DOTFILES_PRIVATE) ok"* ]]
    # NEGATIVE CONTROL: the scan itself ran
    printf 'claude -p "hi"\n' >"$W/.local/src/launch.sh"
    PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
    assert_failure 1
    [[ "$stderr" == *"launch with no PIPELINES.md row"*"launch.sh"* ]]
  done
}

@test "ledger: a push that changes the launch scan builds and runs this worktree's fleet-bench, and leaves it to merge when the build cannot run (ar-12283)" {
  mkrepo; stubs
  deployed 'echo "deployed $*" >>"$CALLS"; echo "launch with no PIPELINES.md row: launcher"; exit 1'
  # cargo builds a fleet-bench that answers as this worktree's scan; STUB_CARGO_RC fails the build
  cat >"$BATS_TEST_TMPDIR/bin/cargo" <<'EOS'
#!/usr/bin/env bash
echo "cargo $*" >>"$CALLS"
[ "${STUB_CARGO_RC:-0}" -eq 0 ] || { echo "error[E0425]: the build"; exit "$STUB_CARGO_RC"; }
mkdir -p .local/src/target/release
printf '#!/usr/bin/env bash\necho "worktree $*" >>"$CALLS"\n' >.local/src/target/release/fleet-bench
chmod +x .local/src/target/release/fleet-bench
EOS
  chmod +x "$BATS_TEST_TMPDIR/bin/cargo"
  export DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$DOTFILES_PRIVATE/.config/agentctl" && : >"$DOTFILES_PRIVATE/.config/agentctl/PIPELINES.md"
  local scan=.local/src/fleet/src/bench/native/launches.rs
  PREPUSH_CHANGED=$scan run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"ledger (launch table: $DOTFILES_PRIVATE) ok"* ]] || fail "$stderr"
  run cat "$CALLS"
  assert_line --regexp "^cargo build --release .*-p fleet --bin fleet-bench$"
  assert_line "worktree ledger --unlisted"
  refute_line --partial deployed

  # NEGATIVE CONTROL: any other change still runs the deployed scan
  : >"$CALLS"
  PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
  assert_failure 1
  run cat "$CALLS"
  assert_line "deployed ledger --unlisted"
  refute_line --partial cargo

  # a build that fails refuses the push with its output
  : >"$CALLS"
  STUB_CARGO_RC=101 PREPUSH_CHANGED=$scan run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"ledger build of this worktree's fleet-bench FAILED"* && "$stderr" == *"error[E0425]: the build"* ]] || fail "$stderr"

  # builds that hold every job leave the step to merge, running neither scan
  : >"$CALLS"
  hold_build "$DOTFILES_AUTOPULL_BUILD_DIR"
  PREPUSH_CHANGED=$scan run --separate-stderr hook
  exec {HELD}>&-
  assert_success
  [[ "$stderr" == *"ledger left to the private ledger.yml on merge: the push changes the launch scan, and its build did not run (other builds held the host's build jobs"* ]] || fail "$stderr"
  [ ! -s "$CALLS" ]

  # a host with no cargo leaves it to merge too, and does not refuse the push
  local sys="$BATS_TEST_TMPDIR/sys"
  mkdir -p "$sys"
  cp -sn /usr/bin/* /bin/* "$sys/" 2>/dev/null || true # -n reports the names /bin repeats
  rm -f "$BATS_TEST_TMPDIR/bin/cargo" "$sys/cargo"
  PATH="$BATS_TEST_TMPDIR/bin:$sys" PREPUSH_CHANGED=$scan run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"this host has no cargo to build it"* ]] || fail "$stderr"
  [ ! -s "$CALLS" ]
}

@test "ledger: a work machine skips it" {
  mkrepo; stubs
  deployed 'echo "fleet-bench $*" >>"$CALLS"; exit 1'
  export DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$DOTFILES_PRIVATE/.config/agentctl" && : >"$DOTFILES_PRIVATE/.config/agentctl/PIPELINES.md"
  echo DOTFILES_ROLE=work >"$DOTFILES_MACHINE_ENV"
  PREPUSH_CHANGED=.local/bin/x run --separate-stderr hook
  assert_success
  ! grep -q fleet-bench "$CALLS"
}

@test "the push range is read from stdin: a new branch is checked against main, a delete and another ref are not" {
  mkrepo; stubs
  printf 'y\n' >"$W/a.sh" && git -C "$W" add a.sh && git -C "$W" commit -qm a
  sha=$(git -C "$W" rev-parse HEAD) zero=0000000000000000000000000000000000000000
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/b $sha refs/heads/b $zero\n' | .githooks/pre-push"
  assert_success
  run cat "$CALLS"
  assert_line "lint --only a.sh"
  : >"$CALLS"
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/b $zero refs/heads/b $sha\n' | .githooks/pre-push"
  assert_success
  [ ! -s "$CALLS" ]
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/o %s refs/heads/o $zero\n' 1111111111111111111111111111111111111111 | .githooks/pre-push"
  assert_success
  [[ "$stderr" == *"is not the checked-out HEAD"* ]]
  [ ! -s "$CALLS" ]
}

@test "a tracked file that differs from HEAD, staged or not, refuses the push before any step; untracked files do not (#6170)" {
  mkrepo; stubs
  printf 'y\n' >"$W/a.sh" && git -C "$W" add a.sh && git -C "$W" commit -qm a
  sha=$(git -C "$W" rev-parse HEAD) zero=0000000000000000000000000000000000000000
  push() { run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/b $sha refs/heads/b $zero\n' | .githooks/pre-push"; }
  printf 'formatted\n' >"$W/a.sh"
  prepush
  assert_failure 1
  [[ "$stderr" == *"tracked files differ from HEAD"* && "$stderr" == *"a.sh"* ]]
  [ ! -s "$CALLS" ]
  git -C "$W" add a.sh
  prepush
  assert_failure 1
  [ ! -s "$CALLS" ]
  git -C "$W" reset -q --hard
  printf 'scratch\n' >"$W/untracked.txt"
  prepush
  assert_success
  run cat "$CALLS"
  assert_line "lint --only a.sh"
}

@test "a push of a bare slot branch named agent-N is refused, while a stamped branch is allowed" {
  mkrepo; stubs
  printf 'y\n' >"$W/a.sh" && git -C "$W" add a.sh && git -C "$W" commit -qm a
  sha=$(git -C "$W" rev-parse HEAD) zero=0000000000000000000000000000000000000000

  # Bare agent-N remote ref is refused
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/b $sha refs/heads/agent-1 $zero\n' | .githooks/pre-push"
  assert_failure 1
  [[ "$stderr" == *"refusing to push bare slot branch 'agent-1'"* ]]

  # Bare agent-N local ref is refused
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/agent-2 $sha refs/heads/b $zero\n' | .githooks/pre-push"
  assert_failure 1
  [[ "$stderr" == *"refusing to push bare slot branch 'agent-2'"* ]]

  # Deleting a remote bare agent-N is allowed
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/agent-1 $zero refs/heads/agent-1 $sha\n' | .githooks/pre-push"
  assert_success

  # Stamped slot branch (agent-N-<stamp>) is allowed
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/agent-1-261110-120000 $sha refs/heads/agent-1-261110-120000 $zero\n' | .githooks/pre-push"
  assert_success
}

# have_toolchain: the pinned rust toolchain runs, by rust.sh's own check (the fast tier's runner
# may have the rustup proxy only, or a listed but partial toolchain). A test never installs one.
have_toolchain() { "$REPO/tests/rust.sh" --toolchain-ready; }

# realrepo: the repo's real lint and rust tools over a one-crate fixture.
realrepo() {
  mkrepo
  mkdir -p "$W/.local/src/tmux" "$W/.local/src/neg/src"
  mkdir -p "$W/tests/fixtures/settings"
  for f in lint.sh cpus.sh lint-files.sh lint-head.awk lint-bare-sleep.awk lint-policy-defaults.py lint-argjson.py lint-mktemp.py lint-dead-code.py lint-port-ratchet.py ratchet_git.py lint-old-names.py lint-layers.py rust_text.py doc_inventory.py fixtures/kblab-routes.tsv fixtures/settings/settings.json rust.sh rust-crates.sh rust-changed.sh rust-inputs.txt rust-toolchain; do
    cp "$REPO/tests/$f" "$W/tests/$f"
  done
  cp "$REPO/.shellcheckrc" "$W/"
  # the tree files the real lint reads: skill-drift with its retired list (RULE 6)
  local lib=(.config/fleet-dispatch/gates.tsv .local/bin/skill-drift .local/lib/dotfiles-repos.sh .local/lib/agent-store.sh .config/agent-stores/stores.json .local/lib/fmt.sh .local/lib/rust_tests.py .local/lib/shape_conf.py .local/src/skill-drift/lib/refs.sh .local/src/skill-drift/lib/run.sh .local/src/skill-drift/lib/static.sh .local/src/skill-drift/lib/usage.sh .config/skill-drift/retired)
  for f in "${lib[@]}"; do mkdir -p "$W/$(dirname "$f")"; cp "$REPO/$f" "$W/$f"; done
  : >"$W/tests/broad.txt"
  # the layer lint's conf (RULE 18): one tool and its module, so the rule reads a tree here too
  mkdir -p "$W/.config/shape-grow" "$W/.local/src/fleet/src"
  printf 'layer 1 agent-queue\nmodule agent-queue queue\n' >"$W/.config/shape-grow/coupling.conf"
  : >"$W/.local/src/fleet/src/queue.rs"
  printf '@test "x" { true; }\n' >"$W/tests/unit/x.bats"
  printf '#!/usr/bin/env bash\n[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0\n' >"$W/.local/src/tmux/editor.sh"
  printf '[package]\nname = "neg"\nversion = "0.1.0"\nedition = "2021"\n' >"$W/.local/src/neg/Cargo.toml"
  printf 'fn main() {\n    println!("hi");\n}\n' >"$W/.local/src/neg/src/main.rs"
  printf '/target\n' >"$W/.local/src/neg/.gitignore"
  # the lockfile only the rust control needs; rust.sh passes --locked
  if have_toolchain; then (cd "$W/.local/src/neg" && RUSTUP_AUTO_INSTALL=0 RUSTUP_TOOLCHAIN=$(<"$REPO/tests/rust-toolchain") cargo generate-lockfile --offline -q); fi
  git -C "$W" add -A
  # the dead-code baseline of this partial tree: its libs' callers are not copied in, so the tree's own list (RULE 15)
  "$W/tests/lint-dead-code.py" --root "$W" --write-baseline >"$W/tests/dead-code.baseline"
  git -C "$W" add -A && git -C "$W" commit -qm base
  git -C "$W" update-ref refs/remotes/origin/main HEAD
}

@test "a command piped into head under pipefail is refused by the house rule, and the fixed file goes through" {
  realrepo
  printf '#!/usr/bin/env bash\nset -euo pipefail\nseq 1 9 | head -n 1\n' >"$W/bad.sh"
  git -C "$W" add bad.sh
  PREPUSH_CHANGED=bad.sh run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"lint FAILED"* && "$stderr" == *"bad.sh"* && "$stderr" == *"piped into head"* ]]
  printf '#!/usr/bin/env bash\nset -euo pipefail\nseq 1 9 | awk "NR<=1"\n' >"$W/bad.sh"
  PREPUSH_CHANGED=bad.sh run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"lint ok"* ]]
}

@test "a sourced file with no shebang is a library: a pipe into grep -q is refused, a here-string goes through (ar-10243)" {
  realrepo
  printf '# shellcheck shell=bash\nhas_x() { seq 1 9 | grep -q 3; }\n' >"$W/lib_like.sh"
  git -C "$W" add lib_like.sh
  PREPUSH_CHANGED=lib_like.sh run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"lint FAILED"* && "$stderr" == *"lib_like.sh:2:"* && "$stderr" == *"here-string"* ]]
  printf '# shellcheck shell=bash\nhas_x() { grep -q 3 <<<"$(seq 1 9)"; }\n' >"$W/lib_like.sh"
  PREPUSH_CHANGED=lib_like.sh run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"lint ok"* ]]
  # the same line in a script with a shebang and no pipefail is not flagged
  printf '#!/usr/bin/env bash\nseq 1 9 | grep -q 3\n' >"$W/plain.sh"
  git -C "$W" add plain.sh
  PREPUSH_CHANGED=plain.sh run --separate-stderr hook
  assert_success
}

@test "the hook requires shellcheck" {
  mkrepo; stubs
  stub tests/lint.sh 'echo "lint req=${LINT_REQUIRE_SHELLCHECK-unset} $*" >>"$CALLS"'
  PREPUSH_CHANGED=a.sh run --separate-stderr hook
  assert_success
  grep -q 'lint req=1 --only a.sh' "$CALLS"
}

# These run the fixture's copy of lint.sh, never "$REPO"'s: the house rules read the whole tree on every call, so
# five calls over the real one grew with every rule, this file to 365 s by 2026-12-22. In a PR shard they also read
# base blobs the blob:none checkout leaves out, and with no network git spent 0.6 s failing to fetch each (ar-11461).
@test "no fast test runs the repo's own lint.sh over the whole tree (ar-11461)" {
  whole_tree() { grep -rnE --include='*.bats' --include='*.bash' '\$\{?([A-Z_]{2,}|[A-VX-Z])\}?"?(/\.\.)*(/tests)?/lint\.sh"?([[:space:]]|$)' "$@"; }
  run whole_tree "$REPO/tests/unit" "$REPO/tests/integ"
  assert_output ''
  # Negative control: each form of the call is found, with --only, a rule name, no args, or the quote after the variable.
  printf 'run "%s/tests/lint.sh" --only x\nrun "%s/tests/lint.sh"\nrun "%s/tests/lint.sh" shellcheck\nrun "%s"/tests/lint.sh --only x\n' '$REPO' '$REPO' '$REPO' '$REPO' >"$BATS_TEST_TMPDIR/bad.bats"
  run whole_tree "$BATS_TEST_TMPDIR"
  [[ $(grep -c 'bad.bats:' <<<"$output") == 4 ]]
}

@test "lint.sh fails on a missing shellcheck only when it is required" {
  realrepo
  # shellcheck pointed at a path that does not exist
  # the skipped list may name others first: a checkout with no base (a merge_group run) also skips argjson (ar-9291)
  LINT_SHELLCHECK_BIN=/nonexistent/shellcheck run --separate-stderr "$W/tests/lint.sh" --only "$W/tests/lint.sh"
  [[ "$output" == *"shellcheck: NOT INSTALLED (skipped)"* && "$output" =~ "SKIPPED (not installed): "([^,[:space:]]+,)*shellcheck(,|[[:space:]]|$) ]]
  LINT_REQUIRE_SHELLCHECK=1 LINT_SHELLCHECK_BIN=/nonexistent/shellcheck run --separate-stderr "$W/tests/lint.sh" --only "$W/tests/lint.sh"
  assert_failure 1
  [[ "$stderr" == *"NOT INSTALLED, and this run requires it"* && "$stderr" == *"pacman -S shellcheck"* ]]
}

@test "lint.sh runs shellcheck in batches, and one failing or killed batch fails the gate (ar-8476, ar-11787)" {
  realrepo
  local sc="$BATS_TEST_TMPDIR/sc" calls="$BATS_TEST_TMPDIR/sc-calls" files=() i how
  # one line per process: how many files it got; the process that gets cpus.sh, in the last batch, fails or kills its job
  printf '#!/bin/sh\nn=0; hit=; for a; do case $a in -*) ;; *) n=$((n+1));; esac; case $a in */cpus.sh) hit=1;; esac; done\necho "$n" >>"%s"\n[ -z "$hit" ] || eval "$SC_HIT"\n' "$calls" >"$sc"
  chmod +x "$sc"
  for i in $(seq 1 24); do files+=("$W/tests/lint.sh"); done
  files+=("$W/tests/cpus.sh")
  # only the shellcheck lines are asserted: the house rules scan the whole tree and may fail for their own reasons
  for how in 'exit 1' 'kill -9 $PPID'; do
    : >"$calls"
    SC_HIT=$how LINT_SHELLCHECK_BIN="$sc" run --separate-stderr "$W/tests/lint.sh" --only "${files[@]}"
    assert_failure 1
    [ "$(sort -n "$calls" | paste -sd,)" = "5,10,10" ]
    [[ "$stderr" == *"shellcheck: FAILED at severity=error (25 files)"* ]] || fail "$how: $stderr"
  done
  [[ "$stderr" == *"lint: shellcheck-20 did not finish"* ]] || fail "$stderr"
}

@test "lint.sh fails on a listed rule with no function, and on a rule function no list names (ar-11787)" {
  realrepo
  cd "$W"
  run tests/lint.sh --only tests/lint.sh
  refute_output --partial 'the rule lists'
  sed -i.orig 's/^rule_layers()/rule_strays()/' tests/lint.sh
  run tests/lint.sh --only tests/lint.sh
  assert_failure
  assert_output --partial 'the rule lists and the rule_ functions differ: layers strays'
}

@test "lint.sh stops the shellcheck pass at LINT_DEADLINE, naming how far it got and the pod's CPU (ar-10331)" {
  realrepo
  local sc="$BATS_TEST_TMPDIR/sc" calls="$BATS_TEST_TMPDIR/sc-calls" files=() i
  printf '#!/bin/sh\necho called >>"%s"\n' "$calls" >"$sc"
  chmod +x "$sc"
  for i in $(seq 1 30); do files+=("$W/tests/lint.sh"); done
  LINT_DEADLINE=$(($(date +%s) - 1)) LINT_SHELLCHECK_BIN="$sc" run --separate-stderr "$W/tests/lint.sh" --only "${files[@]}"
  [ ! -e "$calls" ]
  [[ "$stderr" == *"shellcheck: STOPPED at the lint deadline, 0 of 30 files checked"* ]]
  [[ "$stderr" == *"shellcheck: this container's cgroup: cpu.weight "* ]]
  [[ "$stderr" == *"shellcheck: FAILED at severity=error (30 files)"* ]]
  # Negative control: a deadline still ahead runs every batch, under its cap, and passes.
  LINT_DEADLINE=$(($(date +%s) + 3600)) LINT_SHELLCHECK_BIN="$sc" run --separate-stderr "$W/tests/lint.sh" --only "${files[@]}"
  [ "$(wc -l <"$calls")" -eq 3 ]
  [[ "$output" == *"shellcheck: clean at severity=error (30 files)"* ]]
  [[ "$stderr" != *"STOPPED"* ]]
}

@test "lint.sh ends a stalled rule at LINT_DEADLINE, names it and prints the others' reports (ar-11787)" {
  realrepo
  cd "$W"
  stub sc 'exit 0'
  # one job at a time, so the shellcheck batch is still waiting behind the stalled rule at the deadline
  printf '#!/bin/sh\necho 1\n' >tests/cpus.sh
  sed -i.orig 's/^rule_layers() {$/&\n  read -rt 120 _ <> <(:)/' tests/lint.sh
  LINT_DEADLINE=$(($(date +%s) + 10)) LINT_SHELLCHECK_BIN="$W/sc" run --separate-stderr tests/lint.sh --only tests/cpus.sh
  assert_failure 1
  assert_line 'house-rules: every tmux script has a source guard'
  [[ "$stderr" == *"lint: layers did not finish"* ]] || fail "$stderr"
  # a batch that never started is not counted as checked
  [[ "$stderr" == *"shellcheck: STOPPED at the lint deadline, 0 of 1 files checked"* ]] || fail "$stderr"
}

@test "lint.sh started past LINT_DEADLINE starts no rule, so a stalled one cannot hold the job (ar-11787)" {
  realrepo
  cd "$W"
  stub sc 'exit 0'
  sed -i.orig 's/^rule_layers() {$/&\n  read -rt 120 _ <> <(:)/' tests/lint.sh
  LINT_DEADLINE=$(($(date +%s) - 1)) LINT_SHELLCHECK_BIN="$W/sc" run --separate-stderr timeout 60 tests/lint.sh --only tests/cpus.sh
  assert_failure 1
  [[ "$stderr" == *"lint: layers did not finish"* ]] || fail "$stderr"
  [[ "$stderr" == *"lint: sed-subjects did not finish"* ]] || fail "$stderr"
}

@test "the lint job's LINT_GUARD is its timeout-minutes in seconds and its clock starts after the queue check (ar-10331)" {
  run python3 -I - "$WF" <<'PY'
import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["lint"]
steps = job["steps"]
names = [s.get("name") or s.get("uses") for s in steps]
clock, lint = names.index("Start the job's clock"), steps[names.index("lint")]
env = lint["env"]
print(int(env["LINT_GUARD"]) == 60 * int(job["timeout-minutes"]), 0 < int(env["LINT_STOP_MARGIN"]) < int(env["LINT_GUARD"]),
      clock, "LINT_START_S=" in steps[clock]["run"], "LINT_DEADLINE=" in lint["run"])
PY
  assert_success
  assert_output "True True 1 True True"
}

@test "lint.sh --changed checks only the shell files the branch changes, and a bare file list is refused before any lint (ar-7708)" {
  realrepo
  export CALLS
  stub sc 'printf "%s\n" "$@" >>"$CALLS"'
  printf '#!/usr/bin/env bash\necho committed\n' >"$W/committed.sh"
  git -C "$W" add committed.sh && git -C "$W" commit -qm branch
  printf '#!/usr/bin/env bash\necho staged\n' >"$W/staged.sh"
  git -C "$W" add staged.sh
  printf '# edited\n' >>"$W/.local/lib/fmt.sh"
  (cd "$W" && LINT_SHELLCHECK_BIN="$W/sc" tests/lint.sh --changed)
  run bash -c 'grep -v "^-" "$1" | LC_ALL=C sort' _ "$CALLS"
  assert_output $'.local/lib/fmt.sh\ncommitted.sh\nstaged.sh'
  : >"$CALLS"
  run --separate-stderr bash -c 'cd "$1" && LINT_SHELLCHECK_BIN="$1/sc" tests/lint.sh committed.sh' _ "$W"
  assert_failure 2
  [[ "$stderr" == *"usage: tests/lint.sh"* ]]
  [ ! -s "$CALLS" ]
}

@test "lint.sh --changed reads only the changed files for its per-file rules, and finds each of their faults there (ar-12203)" {
  realrepo
  stub sc 'exit 0'
  # The base's own faults: a bare sleep, a pipe into head, stderr silenced after the file opens.
  printf '@test "x" {\n  sleep 1\n  ls | head -1\n}\n' >"$W/tests/unit/old.bats"
  late='2>/dev/null'  # apart, so this file holds no such line itself
  printf '#!/usr/bin/env bash\nread -r x <"$f" %s\n' "$late" >"$W/old.sh"
  git -C "$W" add -A && git -C "$W" commit -qm old && git -C "$W" update-ref refs/remotes/origin/main HEAD
  LINT_SHELLCHECK_BIN="$W/sc" run --separate-stderr "$W/tests/lint.sh" --only "$W/tests/lint.sh"
  [[ "$stderr" == *"tests/unit/old.bats:2:sleep 1"* && "$stderr" == *"tests/unit/old.bats:3:"*"head -1"* && "$stderr" == *"old.sh:2:"* ]] || fail "$stderr"
  # A branch that changes nothing reads no file for them (an empty list is not the whole tree).
  run --separate-stderr bash -c 'cd "$1" && LINT_SHELLCHECK_BIN="$1/sc" tests/lint.sh --changed' _ "$W"
  [[ "$output" == *"redirect-order: --changed names no file"* ]] || fail "$output"
  [[ "$stderr" != *old.bats* && "$stderr" != *old.sh* ]] || fail "$stderr"
  # The branch adds the same three in its own files: --changed names those, and not the base's.
  cp "$W/tests/unit/old.bats" "$W/tests/unit/new.bats"
  cp "$W/old.sh" "$W/new.sh"
  git -C "$W" add -A
  run --separate-stderr bash -c 'cd "$1" && LINT_SHELLCHECK_BIN="$1/sc" tests/lint.sh --changed' _ "$W"
  assert_failure
  [[ "$stderr" == *"tests/unit/new.bats:2:sleep 1"* && "$stderr" == *"tests/unit/new.bats:3:"*"head -1"* && "$stderr" == *"new.sh:2:"* ]] || fail "$stderr"
  [[ "$stderr" != *old.bats* && "$stderr" != *old.sh* ]] || fail "$stderr"
}

@test "lint.sh reads the bats files for a pipe into grep -q or head, which a sourced pipefail makes a false no (ar-11554)" {
  realrepo
  stub sc 'exit 0'
  printf '@test "x" {\n  %s\n}\n' 'sed -n 1,9p f | grep -q "^- (external) " || false' >"$W/tests/unit/piped.bats"
  LINT_SHELLCHECK_BIN="$W/sc" run --separate-stderr "$W/tests/lint.sh" --only "$W/tests/lint.sh"
  assert_failure
  [[ "$stderr" == *"  tests/unit/piped.bats:2:"*"grep -q"* ]] || fail "$stderr"
  # the here-string form passes the same rule
  printf '@test "x" {\n  %s\n}\n' 'grep -q "^- (external) " <<<"$(sed -n 1,9p f)" || false' >"$W/tests/unit/piped.bats"
  LINT_SHELLCHECK_BIN="$W/sc" run --separate-stderr "$W/tests/lint.sh" --only "$W/tests/lint.sh"
  [[ "$output" == *"no command piped into head or grep -q under pipefail"* ]] || fail "$stderr"
}

@test "a shellcheck error is refused" {
  command -v shellcheck >/dev/null || skip "shellcheck is not installed on this host; CI runs it"
  realrepo
  printf '#!/usr/bin/env bash\nif true; then\n  echo hi\n' >"$W/bad.sh"
  git -C "$W" add bad.sh
  PREPUSH_CHANGED=bad.sh run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"bad.sh"* ]]
}

@test "rust.sh installs no toolchain that already runs; an unlisted one never reaches the proxy; a listed one whose clippy is missing is installed" {
  realrepo
  tc=$(<"$REPO/tests/rust-toolchain")
  bin="$BATS_TEST_TMPDIR/bin"; mkdir -p "$bin"
  printf '#!/usr/bin/env bash\necho "rustup $*" >>"$CALLS"\n[ "$1 $2" = "toolchain list" ] && [ -z "${STUB_UNLISTED:-}" ] && echo "%s-x86_64-unknown-linux-gnu"\nexit 0\n' "$tc" >"$bin/rustup"
  printf '#!/usr/bin/env bash\necho "cargo $*" >>"$CALLS"\n[ "$1 $2" = "clippy --version" ] && [ -n "${STUB_NO_CLIPPY:-}" ] && exit 1\nexit 0\n' >"$bin/cargo"
  printf '#!/usr/bin/env bash\nexit 0\n' >"$bin/rustc"
  chmod +x "$bin"/*
  export CALLS RUSTUP_HOME="$BATS_TEST_TMPDIR/rustup"
  PATH="$bin:$PATH" run --separate-stderr "$W/tests/rust.sh" --toolchain-ready
  assert_success
  PATH="$bin:$PATH" CLIPPY=1 RUST_TESTS=0 run --separate-stderr "$W/tests/rust.sh" .local/src/neg
  assert_success
  run ! grep -q 'toolchain install' "$CALLS"
  : >"$CALLS"
  STUB_UNLISTED=1 PATH="$bin:$PATH" run --separate-stderr "$W/tests/rust.sh" --toolchain-ready
  assert_failure
  run ! grep -q '^cargo' "$CALLS"
  STUB_NO_CLIPPY=1 PATH="$bin:$PATH" run --separate-stderr "$W/tests/rust.sh" --toolchain-ready
  assert_failure
  STUB_NO_CLIPPY=1 PATH="$bin:$PATH" CLIPPY=1 RUST_TESTS=0 run --separate-stderr "$W/tests/rust.sh" .local/src/neg
  assert_success
  grep -q "rustup toolchain install $tc --profile minimal -c clippy,rustfmt" "$CALLS"
  if command -v flock >/dev/null; then [ -e "$RUSTUP_HOME/dotfiles-install.lock" ]; fi
}

@test "a clippy sort_by hit is refused naming the crate, a raw fs::rename under fleet's clippy.toml is refused, and a misformatted line is refused" {
  have_toolchain || skip "the pinned rust toolchain is not installed here; the rust job runs tests/rust.sh itself"
  realrepo
  printf 'fn main() {\n    let mut v = vec!["a", "bb"];\n    v.sort_by(|a, b| a.len().cmp(&b.len()));\n    println!("{v:?}");\n}\n' >"$W/.local/src/neg/src/main.rs"
  PREPUSH_CHANGED=.local/src/neg/src/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"rust fmt+clippy"* && "$stderr" == *"FAILED"* && "$stderr" == *"clippy: neg FAILED"* ]]
  # fleet's ban on a hand-rolled temp-and-rename (ar-12364): a raw rename fails, a move marked as one passes
  cp "$REPO/.local/src/fleet/clippy.toml" "$W/.local/src/neg/clippy.toml"
  printf 'fn main() {\n    let _ = std::fs::rename("a.tmp", "a");\n}\n' >"$W/.local/src/neg/src/main.rs"
  PREPUSH_CHANGED=.local/src/neg/src/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"clippy: neg FAILED"* ]] || fail "$stderr"
  printf '#[allow(clippy::disallowed_methods, reason = "a move")]\nfn main() {\n    let _ = std::fs::rename("a", "b");\n}\n' >"$W/.local/src/neg/src/main.rs"
  PREPUSH_CHANGED=.local/src/neg/src/main.rs run --separate-stderr hook
  assert_success
  rm "$W/.local/src/neg/clippy.toml"
  printf 'fn main() {  println!("hi") ;\n}\n' >"$W/.local/src/neg/src/main.rs"
  PREPUSH_CHANGED=.local/src/neg/src/main.rs run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"cargo fmt: neg FAILED"* ]]
  printf 'fn main() {\n    println!("hi");\n}\n' >"$W/.local/src/neg/src/main.rs"
  PREPUSH_CHANGED=.local/src/neg/src/main.rs run --separate-stderr hook
  assert_success
  [[ "$stderr" == *"rust fmt+clippy ok"* ]]
}

@test "two worktrees whose build.rs differ each run their own build script, never the other's (ar-10674)" {
  have_toolchain || skip "the pinned rust toolchain is not installed here; the rust job runs this test"
  realrepo
  local crate=.local/src/neg two="$BATS_TEST_TMPDIR/two"
  git -C "$W" worktree add -q -b two "$two"
  printf 'fn main() {}\n' >"$two/$crate/build.rs"
  git -C "$two" add "$crate/build.rs" && git -C "$two" commit -qm "build script two"
  # one's build script panics outside its own tree, as agent-5's did on a dir agent-13 had deleted
  printf 'fn main() {\n    assert!(\n        std::path::Path::new("only-in-one").exists(),\n        "ran the build script of another worktree"\n    );\n}\n' >"$W/$crate/build.rs"
  : >"$W/$crate/only-in-one"
  git -C "$W" add "$crate" && git -C "$W" commit -qm "build script one"
  PREPUSH_CHANGED=$crate/src/main.rs run --separate-stderr hook
  assert_success
  # two's build script predates one's build and its source changed after it: a target shared with one
  # calls one's compiled build script fresh and reruns it in two, where it panics
  touch -d 2000-01-01 "$two/$crate/build.rs" "$two/$crate/Cargo.toml" "$two/$crate/Cargo.lock"
  touch "$two/$crate/src/main.rs"
  PREPUSH_CHANGED=$crate/src/main.rs run --separate-stderr bash -c 'cd "$1" && .githooks/pre-push </dev/null' _ "$two"
  assert_success
  [[ "$stderr" == *"rust fmt+clippy ok"* ]]
}

@test "the steps run without the repo variables git exports to a hook, so a test's git cannot reach the real repo" {
  mkrepo; stubs
  stub tests/lint.sh 'echo "lint GIT_DIR=${GIT_DIR-unset} GIT_INDEX_FILE=${GIT_INDEX_FILE-unset}" >>"$CALLS"'
  GIT_DIR="$W/.git" GIT_INDEX_FILE="$W/.git/index" PREPUSH_CHANGED=a.sh run hook
  assert_success
  run cat "$CALLS"
  assert_line "lint GIT_DIR=unset GIT_INDEX_FILE=unset"
}

@test "a merge of main into the branch does not bring main's changes into the check" {
  mkrepo; stubs
  git -C "$W" checkout -q -b feat
  printf 'y\n' >"$W/a.sh" && git -C "$W" add a.sh && git -C "$W" commit -qm a
  pushed=$(git -C "$W" rev-parse HEAD) zero=0000000000000000000000000000000000000000
  git -C "$W" checkout -q main
  printf 'z\n' >"$W/b.sh" && git -C "$W" add b.sh && git -C "$W" commit -qm b
  git -C "$W" update-ref refs/remotes/origin/main HEAD
  git -C "$W" checkout -q feat && git -C "$W" merge -q --no-edit main
  sha=$(git -C "$W" rev-parse HEAD)
  run --separate-stderr bash -c "cd '$W' && printf 'refs/heads/feat $sha refs/heads/feat $pushed\n' | .githooks/pre-push"
  assert_success
  run cat "$CALLS"
  assert_line "lint --only a.sh"
}

@test "a tests/lint-files.sh that fails refuses the push, and the seam says it is set" {
  mkrepo; stubs
  stub tests/lint-files.sh 'echo boom >&2; exit 1'
  PREPUSH_CHANGED=a.sh run --separate-stderr hook
  assert_failure 1
  [[ "$stderr" == *"lint-files.sh failed"* && "$stderr" == *"PREPUSH_CHANGED is set"* ]]
}

# ghpr <output> [rc]: a stand-in for gh on PATH that logs its call and prints <output>, the open PR as the
# hook's --jq prints it ("pr" then the body), or nothing when none is open.
ghpr() {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '%s' "$1" >"$BATS_TEST_TMPDIR/gh.out"
  printf '#!/usr/bin/env bash\necho "gh $*" >>"%s"\ncat "%s"\nexit %s\n' "$CALLS" "$BATS_TEST_TMPDIR/gh.out" "${2:-0}" >"$BATS_TEST_TMPDIR/bin/gh"
  chmod +x "$BATS_TEST_TMPDIR/bin/gh"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# shapebranch <message...>: origin/main at a commit with a shape-grow stand-in that logs its call and body and
# fails on a Bash: line in the body, as the real one does on a stale one; then branch feat with one commit.
shapebranch() {
  mkrepo; stubs
  stub .local/bin/shape-grow 'echo "shape $*" >>"$CALLS"; sed "s/^/body: /" "$2" >>"$CALLS"; ! grep -q "^Bash:" "$2" && exit "${STUB_SHAPE_RC:-0}"'
  git -C "$W" add .local/bin/shape-grow && git -C "$W" commit -qm tool
  git -C "$W" update-ref refs/remotes/origin/main HEAD
  base=$(git -C "$W" rev-parse HEAD)
  git -C "$W" checkout -q -b feat
  printf 'y\n' >"$W/a.sh" && git -C "$W" add a.sh && git -C "$W" commit -qm 'a' "$@"
  sha=$(git -C "$W" rev-parse HEAD) zero=0000000000000000000000000000000000000000
}

prepush() { run --separate-stderr "$@" bash -c "cd '$W' && printf 'refs/heads/feat $sha refs/heads/feat $zero\n' | .githooks/pre-push"; }

@test "shape-grow with no open PR reads the branch's commit messages as the body; a red one refuses; the seam skips it" {
  shapebranch -m 'Dup: ar-9 a.sh'
  ghpr ''
  prepush
  assert_success
  [[ "$stderr" == *"copy+shape (shape-grow) ok"* ]]
  run cat "$CALLS"
  assert_line --partial "gh pr list --head feat --state open"
  assert_line --regexp "^shape --body .* $base $sha\$"
  assert_line "body: Dup: ar-9 a.sh"
  : >"$CALLS"
  prepush env STUB_SHAPE_RC=1
  assert_failure
  [[ "$stderr" == *"copy+shape (shape-grow) FAILED"* ]]
  : >"$CALLS"
  run --separate-stderr env PREPUSH_CHANGED=a.sh bash -c "cd '$W' && .githooks/pre-push </dev/null"
  assert_success
  run grep -c '^shape ' "$CALLS"
  assert_output 0
}

@test "a stale Bash: line in pushed history does not refuse the push when the open PR's body, CI's body, is clean (ar-12207)" {
  shapebranch -m 'Bash: ar-1 fleet-x'
  ghpr $'pr\nSummary.\nDup: ar-9 a.sh'
  prepush
  assert_success
  [[ "$stderr" == *"copy+shape (shape-grow) ok"* ]]
  run cat "$CALLS"
  assert_line "body: Dup: ar-9 a.sh"
  refute_line --partial "Bash: ar-1"
  # The same history with no PR open reads the messages, and the stand-in refuses it as CI would that body.
  : >"$CALLS"
  ghpr ''
  prepush
  assert_failure
  [[ "$stderr" == *"copy+shape (shape-grow) FAILED"* ]]
  # An open PR with an empty body is an empty body, not the messages.
  : >"$CALLS"
  ghpr 'pr'
  prepush
  assert_success
  run grep -c 'Bash:' "$CALLS"
  assert_output 0
}

@test "a PR lookup that fails leaves shape-grow to CI and says so" {
  shapebranch -m 'Bash: ar-1 fleet-x'
  ghpr '' 1
  prepush
  assert_success
  [[ "$stderr" == *"copy+shape (shape-grow) left to CI: the pull request of feat could not be read"* ]]
  run grep -c '^shape ' "$CALLS"
  assert_output 0
}
