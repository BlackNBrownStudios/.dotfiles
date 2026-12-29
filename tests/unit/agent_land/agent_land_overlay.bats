#!/usr/bin/env bats
# overlay gate (fleet src/land/gate/overlay.rs, hc-1859): a public dotfiles PR whose head the queue doc suites find red against
# private main, and green at its base, is held until the private row it needs lands. Real git and bats over
# two sandbox repos: the public one's queue-doc.yml names one suite, ids.bats, which checks that every id the
# public code names is a row of the private repo (and, with a `both` file, every row an id: a fact checked both ways).

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/slice'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  T=$BATS_TEST_TMPDIR
  export XDG_CACHE_HOME="$T/cache" AGENT_LAND_OVERLAY_REPO=o/r AGENT_LAND_OVERLAY_PRIVATE="$T/priv" AGENT_LAND_OVERLAY_VENDOR="$REPO_ROOT/tests/vendor"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
  # The forges: GitHub has no open PR, and Forgejo's search answers from private.pr, noting the owner it was asked for.
  export SO_FORGEJO_HOSTS=forge.example SO_RBW="$T/forge/rbw" AGENT_HOLD_DIR="$T/holds" PATH="$T/forge:$PATH" T
  mkdir -p "$T/forge"
  echo '[]' >"$T/private.pr"
  printf '#!/bin/sh\necho "[]"\n' >"$T/forge/gh"
  printf '#!/bin/sh\necho tok\n' >"$T/forge/rbw"
  cat >"$T/forge/curl" <<'EOF'
#!/usr/bin/env bash
case "${*: -1}" in
*/api/v1/users/*) printf '{"login":"o"}\n200\n' ;;
*/issues/search*page=1) grep -o 'owner=[^&]*' <<<"${*: -1}" | cut -d= -f2 >"$T/owner"; cat "$T/private.pr" ;;
*) echo '[]' ;;
esac
EOF
  chmod +x "$T/forge/"*

  # The public repo: main names id a; the PR head names b too.
  git init -q --bare -b main "$T/pub.git"
  git clone -q "$T/pub.git" "$T/pub" 2>/dev/null
  mkdir -p "$T/pub/.github/workflows" "$T/pub/tests/unit"
  printf 'jobs:\n  run: public/tests/vendor/bats-core/bin/bats public/tests/unit/ids.bats\n' >"$T/pub/.github/workflows/queue-doc.yml"
  cat >"$T/pub/tests/unit/ids.bats" <<'EOF'
@test "every id the code names is a private row" {
  for id in $(cat "$BATS_TEST_DIRNAME/../../code.ids"); do grep -qx "$id" "$DOTFILES_PRIVATE/rows" || { echo "no row: $id"; return 1; }; done
}
@test "every private row is an id the code names" {
  [ -f "$BATS_TEST_DIRNAME/../../both" ] || return 0
  for id in $(cat "$DOTFILES_PRIVATE/rows"); do grep -qx "$id" "$BATS_TEST_DIRNAME/../../code.ids" || { echo "no id: $id"; return 1; }; done
}
EOF
  echo a >"$T/pub/code.ids"
  git -C "$T/pub" add -A && git -C "$T/pub" commit -qm base && git -C "$T/pub" push -q origin main 2>/dev/null
  git -C "$T/pub" checkout -qb pr-42
  printf 'a\nb\n' >"$T/pub/code.ids"
  git -C "$T/pub" commit -qam 'names b'

  # The private repo: main has row a; its open PR #7 adds b.
  git init -q --bare -b main "$T/priv.git"
  git clone -q "$T/priv.git" "$T/priv" 2>/dev/null
  echo a >"$T/priv/rows"
  git -C "$T/priv" add -A && git -C "$T/priv" commit -qm base && git -C "$T/priv" push -q origin main 2>/dev/null
  git -C "$T/priv" checkout -qb row-b
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin HEAD:refs/pull/7/head 2>/dev/null
  git -C "$T/priv" checkout -q main
}

# land [pr_ref]: the overlay gate alone (fleet src/land/run/one.rs), from the PR's checkout.
land() {
  cd "$T/pub"
  "$REPO_ROOT/.local/bin/agent-land" store gate -- overlay <<EOF
{"pr":"42","pr_ref":"${1:-o/r#42}","item":"hc-x","base":"main","head":"$(git rev-parse HEAD)"}
EOF
}

# private_pr [N]: the Forgejo search finds the open private PR #N (7) naming the item.
private_pr() {
  echo '[{"number":'"${1:-7}"',"repository":{"full_name":"kblack0610/.dotfiles-private"},"body":"Item: hc-x"}]' >"$T/private.pr"
}

@test "a head red against private main with no private PR naming its item is refused, naming the case" {
  run land
  assert_failure 2
  assert_output --partial 'tests/unit/ids.bats: every id the code names is a private row'
  assert_output --partial 'no open Forgejo .dotfiles-private PR names hc-x'
}

@test "the default overlay repo is the public repo's current slug, so its PR is gated with no override" {
  private_pr
  unset AGENT_LAND_OVERLAY_REPO
  run land BlackNBrownStudios/.dotfiles#42
  assert_failure 2
  assert_output --partial 'until kblack0610/.dotfiles-private#7 lands'
}

@test "a gate killed past its trap leaves nothing: a dead gate's dir and any other overlay entry go, a live gate's stays" {
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  dead=$(bash -c 'echo $$')
  mkdir -p "$T/cache/agent-land/overlay.$dead/target/debug" "$T/cache/agent-land/overlay-target/debug" "$T/cache/agent-land/overlay.$$"
  run land
  assert_success
  [ ! -e "$T/cache/agent-land/overlay.$dead" ]
  [ ! -e "$T/cache/agent-land/overlay-target" ]
  [ -d "$T/cache/agent-land/overlay.$$" ]
}

@test "a head red against private main is refused, naming the open private PR to land first with --partial" {
  private_pr
  run land
  assert_failure 2
  assert_output --partial 'until kblack0610/.dotfiles-private#7 lands'
  assert_output --partial 'agent-land 7 --repo kblack0610/.dotfiles-private --item hc-x --partial'
}

@test "the private PR is searched under the owner of the private checkout's origin, not the public PR's org" {
  private_pr
  git -C "$T/priv" config url."$T/priv.git".insteadOf https://forge.example/kblack0610/.dotfiles-private.git
  git -C "$T/priv" remote set-url origin https://forge.example/kblack0610/.dotfiles-private.git
  export AGENT_LAND_OVERLAY_REPO=kblack0610-lab/.dotfiles
  run land kblack0610-lab/.dotfiles#42
  assert_failure 2
  assert_output --partial 'until kblack0610/.dotfiles-private#7 lands'
  assert_equal "$(cat "$T/owner")" kblack0610
}

@test "a private checkout whose origin names no owner refuses the search, never the public PR's org" {
  private_pr
  git -C "$T/priv" remote set-url origin origin-without-owner
  git -C "$T/priv" config url."$T/priv.git".insteadOf origin-without-owner
  export AGENT_LAND_OVERLAY_REPO=kblack0610-lab/.dotfiles
  run land kblack0610-lab/.dotfiles#42
  assert_failure
  assert_output --partial 'names no owner'
}

@test "a head still red with the private PR applied is refused, naming both" {
  private_pr 9
  git -C "$T/priv" checkout -qb wrong && echo c >>"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row c, not b' && git -C "$T/priv" push -q origin HEAD:refs/pull/9/head 2>/dev/null
  git -C "$T/priv" checkout -q main
  run land
  assert_failure 2
  assert_output --partial 'still red with kblack0610/.dotfiles-private#9 applied'
}

@test "once the private row is on private main the head lands, and the clones are gone" {
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  run land
  assert_success
  assert_output --partial 'the queue doc suites pass with #42 against private main'
  [ -z "$(ls -A "$T/cache/agent-land")" ]
}

@test "a case already red at the base is not the head's: it does not hold the landing" {
  echo z >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'no row a' && git -C "$T/priv" push -q origin main 2>/dev/null
  run land
  assert_success
  assert_output --partial 'the queue doc suites pass with #42'
}

@test "a case already red at the base that the head fails differently holds the landing (ar-11865)" {
  echo z >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'no row a' && git -C "$T/priv" push -q origin main 2>/dev/null
  printf 'b\na\n' >"$T/pub/code.ids"
  git -C "$T/pub" commit -qam 'names b first'
  run land
  assert_failure
  assert_output --partial 'tests/unit/ids.bats: every id the code names is a private row [detail '
}

@test "a fact checked both ways lands the head first, with a line naming the private PR to land next" {
  private_pr 8
  touch "$T/pub/both"
  git -C "$T/pub" add both && git -C "$T/pub" commit -qm both
  git -C "$T/pub" push -q origin HEAD:main 2>/dev/null && git -C "$T/pub" fetch -q origin
  printf 'a\nb\nc\n' >"$T/pub/code.ids"
  git -C "$T/pub" commit -qam 'names c'
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  git -C "$T/priv" checkout -qb row-c && printf 'a\nb\nc\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row c' && git -C "$T/priv" push -q origin HEAD:refs/pull/8/head 2>/dev/null
  run land
  assert_success
  assert_output --partial 'each need the other'
  assert_output --partial 'land it next (agent-land 8 --repo kblack0610/.dotfiles-private --item hc-x)'
}

@test "a head behind main is checked merged with main, so a row private main dropped with it gives no land-first advice (ar-11510)" {
  # #6823 and dotfiles-private#670: the head drops id a and its private PR row a, while public main and private main both
  # dropped o after the head was cut. Read at the merge base, o was red on both sides and hid that #8 needs the head.
  private_pr 8
  git -C "$T/pub" checkout -q main
  printf 'a\nc\nd\ne\no\n' >"$T/pub/code.ids" && touch "$T/pub/both"
  git -C "$T/pub" add -A && git -C "$T/pub" commit -qm 'names o, both ways' && git -C "$T/pub" push -q origin main 2>/dev/null
  git -C "$T/pub" checkout -qB pr-42
  printf 'c\nd\ne\no\n' >"$T/pub/code.ids" && git -C "$T/pub" commit -qam 'drops a'
  git -C "$T/pub" checkout -q main
  printf 'a\nc\nd\ne\n' >"$T/pub/code.ids" && git -C "$T/pub" commit -qam 'drops o' && git -C "$T/pub" push -q origin main 2>/dev/null
  git -C "$T/pub" checkout -q pr-42 && git -C "$T/pub" fetch -q origin
  printf 'a\nc\nd\ne\no\n' >"$T/priv/rows" && git -C "$T/priv" commit -qam 'rows o' && git -C "$T/priv" push -q origin main 2>/dev/null
  printf 'a\nc\nd\ne\n' >"$T/priv/rows" && git -C "$T/priv" commit -qam 'drops o' && git -C "$T/priv" push -q origin main 2>/dev/null
  git -C "$T/priv" checkout -qb drop-a && printf 'c\nd\ne\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'drops a' && git -C "$T/priv" push -q origin HEAD:refs/pull/8/head 2>/dev/null
  git -C "$T/priv" checkout -q main
  run land
  assert_success
  assert_output --partial "overlay: #42 is behind origin/main, so the gate checks it merged with $(git -C "$T/pub" rev-parse origin/main | cut -c1-8)"
  assert_output --partial 'each need the other'
  refute_output --partial 'land it first'
}

@test "a PR in any other repo runs nothing" {
  rm -rf "$T/priv"
  run land Kblack0610/other#42
  assert_success
  assert_output ''
}

# forge_down: the private checkout's origin cannot be reached, as the private forge's 403 from 2026-12-12 to 12-14 (ar-9726).
forge_down() { git -C "$T/priv" remote set-url origin "$T/unreachable.git"; }

@test "the private forge unreachable, the gate reads the cached origin/main, not the local main, and the head lands" {
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  cached=$(git -C "$T/priv" rev-parse origin/main)
  git -C "$T/priv" reset -q --hard HEAD~1
  forge_down
  run land
  assert_success
  assert_output --partial "fetching private main failed ("
  assert_output --partial "so the gate reads the cached origin/main ${cached:0:8}, committed 20"
  assert_output --partial "the queue doc suites pass with #42 against private main ${cached:0:8}"
}

@test "the private forge unreachable, a head red against the cached main is still refused" {
  forge_down
  run land
  assert_failure 2
  assert_output --partial 'so the gate reads the cached origin/main'
  assert_output --partial 'tests/unit/ids.bats: every id the code names is a private row'
}

@test "the private forge unreachable and no cached origin/main refuses, nothing touched" {
  forge_down
  git -C "$T/priv" update-ref -d refs/remotes/origin/main
  run land
  assert_failure 2
  assert_output --partial "has no cached origin/main, nothing touched"
  [ ! -e "$T/cache/agent-land" ] || [ -z "$(ls -A "$T/cache/agent-land")" ]
}

@test "a private fetch that hangs is cut at the fetch guard and falls back to the cached main" {
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  git -C "$T/priv" config remote.origin.uploadpack 'sleep 5; git-upload-pack'
  export AGENT_LAND_OVERLAY_FETCH_TIMEOUT=1
  run land
  assert_success
  assert_output --partial 'fetching private main failed (timed out after 1s)'
}

# core_head: private main gets row b, and the head adds a fleet crate, the checkout's .local/bin/agent-core link into its
# workspace target/release, and a suite that runs that link, as the settings callers do since P170 (ar-10754). cargo is a stub
# on PATH that writes a dev build into CARGO_TARGET_DIR, fails with CARGO_FAIL set, or never ends with CARGO_HANG set; no user
# bus, so no systemd scope.
core_head() {
  printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b' && git -C "$T/priv" push -q origin main 2>/dev/null
  mkdir -p "$T/pub/.local/src/fleet" "$T/pub/.local/bin" "$T/bin"
  echo '[package]' >"$T/pub/.local/src/fleet/Cargo.toml"
  ln -s ../src/target/release/agent-core "$T/pub/.local/bin/agent-core"
  printf 'jobs:\n  run: bats public/tests/unit/ids.bats public/tests/unit/core.bats\n' >"$T/pub/.github/workflows/queue-doc.yml"
  cat >"$T/pub/tests/unit/core.bats" <<'BATS'
@test "the checkout's agent-core runs, a copy and not a link" {
  core=$BATS_TEST_DIRNAME/../../.local/src/target/release/agent-core
  [ ! -L "$core" ]
  [ "$("$BATS_TEST_DIRNAME/../../.local/bin/agent-core" settings get x)" = "core settings get x" ]
}
BATS
  git -C "$T/pub" add -A && git -C "$T/pub" commit -qm 'the suite runs agent-core'
  cat >"$T/bin/cargo" <<'SH'
#!/usr/bin/env bash
echo "target=$CARGO_TARGET_DIR $* jobs=$CARGO_BUILD_JOBS" >>"$CARGO_LOG"
[ -z "${CARGO_FAIL:-}" ] || { echo 'error: could not compile `fleet` (bin "agent-core")' >&2; exit 101; }
[ -z "${CARGO_HANG:-}" ] || exec tail -f /dev/null
mkdir -p "$CARGO_TARGET_DIR/debug" && printf '#!/bin/sh\necho core "$@"\n' >"$CARGO_TARGET_DIR/debug/agent-core" && chmod +x "$CARGO_TARGET_DIR/debug/agent-core"
SH
  chmod +x "$T/bin/cargo"
  export PATH="$T/bin:$PATH" CARGO_LOG="$T/cargo.log" XDG_RUNTIME_DIR="$T/run"
}

@test "a head whose suite runs the checkout's agent-core gets it built in dev under the build slot, copied in, and lands" {
  core_head
  run land
  assert_success
  assert_output --partial 'the queue doc suites pass with #42'
  # One build: the base has no fleet crate, and the head builds once across its runs.
  assert_equal "$(wc -l <"$T/cargo.log")" 1
  grep -q -- '--profile dev --locked --quiet --manifest-path .*/pub/.local/src/fleet/Cargo.toml --bin agent-core' "$T/cargo.log"
  # The build went to the gate's own target, which goes with its clones: no landing leaves a build behind (ar-10933).
  grep -q '^target=.*/agent-land/overlay\.[0-9]*/target ' "$T/cargo.log"
  [ -z "$(ls -A "$T/cache/agent-land" 2>/dev/null)" ]
  [ -e "$T/cache/dotfiles-autopull/build/build.lock" ]
}

# ci_build: gh finds tests.yml run 11 on the head, whose fleet-bin artifact holds an agent-core and the git ids of the
# inputs it was built from: the head's fleet crate (or CI_FLEET_ID when set) and fleet-bin.sh, which the sandbox lacks.
ci_build() {
  cat >"$T/forge/gh" <<'SH'
#!/usr/bin/env bash
echo "$*" >>"$T/gh.log"
case "$*" in
*"runs?head_sha=$(git -C "$T/pub" rev-parse HEAD)"*) echo 11 ;;
*runs/11/artifacts*) echo 5 ;;
"run download 11 "*)
  d=${!#}
  mkdir -p "$d" && printf '#!/bin/sh\necho core "$@"\n' >"$d/agent-core"
  printf '%s\n.github/actions/fleet-bin/fleet-bin.sh missing\n.local/src/fleet %s\n' "$(uname -m)" "${CI_FLEET_ID:-$(git -C "$T/pub" rev-parse HEAD:.local/src/fleet)}" >"$d/fleet-bin.ids" ;;
*) echo '[]' ;;
esac
SH
  chmod +x "$T/forge/gh"
}

@test "a head whose CI run built agent-core from its inputs takes that build, builds nothing here, and lands (ar-11875)" {
  core_head
  ci_build
  run land
  assert_success
  assert_output --partial "is tests.yml run 11's build of the same inputs, so it builds nothing here"
  assert_output --partial 'the queue doc suites pass with #42'
  [ ! -e "$T/cargo.log" ]
  grep -q '^run download 11 -R o/r -n fleet-bin -D ' "$T/gh.log"
}

@test "a CI build of other inputs is never taken: the gate builds here, saying why (ar-11875)" {
  core_head
  ci_build
  CI_FLEET_ID=0000000000000000000000000000000000000000 run land
  assert_success
  assert_output --partial "builds here: run 11: .local/src/fleet is "
  assert_output --partial ", CI built 0000000000000000000000000000000000000000"
  assert_equal "$(wc -l <"$T/cargo.log")" 1
}

@test "an agent-core build that fails fails the gate, naming the rev and cargo's last line, never a pass" {
  core_head
  export CARGO_FAIL=1
  head=$(git -C "$T/pub" rev-parse HEAD)
  run land
  assert_failure 1
  assert_output --partial "overlay failed: building agent-core at ${head:0:8}: error: could not compile \`fleet\` (bin \"agent-core\")"
  refute_output --partial 'suites pass'
}

@test "the agent-core build is held to the room in the user slice, and with none in time the landing is refused, not failed (ar-11029)" {
  core_head
  printf '#!/bin/sh\necho 8\n' >"$T/bin/nproc" && chmod +x "$T/bin/nproc"
  export DOTFILES_AUTOPULL_BUILD_MEM_MB=6400
  # 6400 MiB of budget would give 2 jobs; the 3464 MiB of room gives 1.
  slice_fixture "$T/cg" 9216 5900
  run land
  assert_success
  grep -q ' jobs=1$' "$T/cargo.log"
  rm "$T/cargo.log"
  slice_fixture "$T/cg" 9216 8156
  AGENT_LAND_OVERLAY_ROOM_SECS=0 run land
  assert_failure 2
  assert_output --partial 'the user slice had no room for a build past 0s'
  assert_output --partial 'nothing touched; re-run'
  refute_output --partial 'overlay failed'
  [ ! -e "$T/cargo.log" ]
}

# slot_held: another job holds the host's build slot (build_slot's fd 7) longer than any limit on the wait, then exits.
# A stub flock stands in for the clock: a try or a limited wait on fd 7 fails, a wait with no limit gets the slot. Every
# other lock is the real one. slot_held <cmd>: <cmd> runs while the landing waits.
slot_held() {
  printf '#!/usr/bin/env bash\n[ "${!#}" = 7 ] || exec %q "$@"\necho "$*" >>%q\n[ $# -eq 1 ] || exit 1\n%s\n' "$(command -v flock)" "$T/flock.log" "${1:-}" >"$T/bin/flock"
  chmod +x "$T/bin/flock"
}

@test "a build slot another job holds past the hung-build guard is waited for, said, and the head lands (ar-11171)" {
  command -v flock >/dev/null || skip 'no flock'
  core_head
  slot_held
  run land
  assert_success
  assert_output --partial "waiting for the host's build slot"
  assert_output --partial 'the queue doc suites pass with #42'
  assert_equal "$(cat "$T/flock.log")" $'-n 7\n7'
}

@test "a build that hangs once it holds the slot it waited for is cut at the guard and fails the gate (ar-11171)" {
  command -v flock >/dev/null || skip 'no flock'
  core_head
  slot_held
  export CARGO_HANG=1 AGENT_LAND_OVERLAY_BUILD_TIMEOUT=1
  head=$(git -C "$T/pub" rev-parse HEAD)
  run land
  assert_failure 1
  assert_output --partial "waiting for the host's build slot"
  assert_output --partial "overlay failed: building agent-core at ${head:0:8}: timed out after 1s"
  refute_output --partial 'suites pass'
}

@test "a private row that lands while the gate waits for the build slot counts: private main is read after the builds (ar-11171)" {
  command -v flock >/dev/null || skip 'no flock'
  core_head
  echo a >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'no row b yet' && git -C "$T/priv" push -q origin main 2>/dev/null
  git -C "$T/priv" checkout -q --detach && printf 'a\nb\n' >"$T/priv/rows"
  git -C "$T/priv" commit -qam 'row b lands' && landed=$(git -C "$T/priv" rev-parse HEAD)
  slot_held "git -C $(printf %q "$T/priv") push -q origin $landed:refs/heads/main 2>/dev/null"
  run land
  assert_success
  assert_output --partial "the queue doc suites pass with #42 against private main ${landed:0:8}"
}

# A fetch in the shared private checkout by another landing (dotfiles-autopull, wt) rewrites its FETCH_HEAD between the
# gate's fetch and its read. The git shim replays that interleave with no timing: right after each gate fetch there, it
# fetches the other ref, main after the PR head and the PR head after main. Read from FETCH_HEAD, private main reads as
# #7's head and the red head passes, or #7's head reads as main and it is "still red with #7 applied" (ar-11558).
@test "another fetch in the private checkout after the gate's own leaves the gate reading the heads it fetched (ar-11558)" {
  private_pr
  real=$(command -v git)
  cat >"$T/forge/git" <<EOF
#!/usr/bin/env bash
"$real" "\$@"; rc=\$?
case "\$*" in
  "-C $T/priv fetch "*refs/pull/7/head*) "$real" -C "$T/priv" fetch -q origin main ;;
  "-C $T/priv fetch "*" main" | "-C $T/priv fetch "*main:*) "$real" -C "$T/priv" fetch -q origin refs/pull/7/head ;;
esac
exit \$rc
EOF
  chmod +x "$T/forge/git"
  run land
  assert_failure 2
  refute_output --partial 'still red with'
  assert_output --partial 'until kblack0610/.dotfiles-private#7 lands'
  # The gate's own ref was read and dropped.
  assert_equal "$(git -C "$T/priv" for-each-ref refs/agent-land)" ''
}
