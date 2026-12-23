#!/usr/bin/env bats
# pr-merge-base.sh: a pull request checkout, shallow and partial as queue-doc.yml's private checkout is, gets its
# base merged in, so a check reads the tree that lands (ar-10552: Forgejo checks out the head alone, and a private
# head behind main read red against public main). Sandbox repos only: a bare origin whose main moved on after the
# PR branch was cut, cloned over file:// at the PR head, depth 1, blob:none.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  PMB="$ROOT/tests/pr-merge-base.sh"
  export HOME="$BATS_TEST_TMPDIR/home" GIT_CONFIG_NOSYSTEM=1
  mkdir -p "$HOME"
  # Its remotes are file:// ones, so their lazy fetches work in a shard with no network (tests/docker.sh).
  unset GIT_NO_LAZY_FETCH
  git config --global user.name t
  git config --global user.email t@localhost
  git config --global init.defaultBranch main
  O="$BATS_TEST_TMPDIR/origin.git" W="$BATS_TEST_TMPDIR/work" C="$BATS_TEST_TMPDIR/checkout"
  git init -q --bare "$O"
  # The lazy blob fetches of a partial clone need both, as Forgejo serves them.
  git -C "$O" config uploadpack.allowFilter true
  git -C "$O" config uploadpack.allowAnySHA1InWant true
  git clone -q "$O" "$W" 2>/dev/null
  echo 'SHARE_H=24' >"$W/conf"
  echo 'keep' >"$W/other"
  git -C "$W" add . && git -C "$W" commit -qm base0
  git -C "$W" push -q origin main
  git -C "$W" checkout -qb pr
  echo 'head change' >"$W/head-file"
  git -C "$W" add . && git -C "$W" commit -qm 'the PR'
  git -C "$W" push -q origin pr
  git -C "$W" checkout -q main
}

# base_moves: main drops the setting after the PR branch was cut, as private #573 did.
base_moves() {
  echo 'NEW=1' >"$W/conf"
  git -C "$W" commit -qam 'drop SHARE_H'
  git -C "$W" push -q origin main
}

# checkout_pr: the PR head as actions/checkout leaves it: depth 1, blob:none, detached.
checkout_pr() {
  git clone -q --depth 1 --filter=blob:none --branch pr "file://$O" "$C" 2>/dev/null
  git -C "$C" checkout -q --detach
}

@test "a head behind its base is merged with it: the base's change and the head's own are both in the tree" {
  base_moves
  checkout_pr
  grep -q SHARE_H "$C/conf"   # the red: the head alone still carries the dropped setting
  run "$PMB" "$C" main
  assert_success
  assert_output --partial 'the head merged with main'
  run cat "$C/conf"
  assert_output 'NEW=1'
  [ -f "$C/head-file" ]
  [ "$(git -C "$C" rev-list --parents -n1 HEAD | wc -w)" -eq 3 ]
  [ "$(git -C "$C" rev-parse --is-shallow-repository)" = false ]
}

@test "a head that conflicts with its base exits 1 with an error line and leaves no merge in progress" {
  base_moves
  git -C "$W" checkout -q pr
  echo 'PR=2' >"$W/conf"
  git -C "$W" commit -qam 'the PR edits conf too'
  git -C "$W" push -q origin pr
  checkout_pr
  before=$(git -C "$C" rev-parse HEAD)
  run "$PMB" "$C" main
  assert_failure 1
  assert_output --partial '::error::the pull request conflicts with main'
  [ "$(git -C "$C" rev-parse HEAD)" = "$before" ]
  run git -C "$C" rev-parse -q --verify MERGE_HEAD
  assert_failure
}

@test "a head already current with its base stays as it is" {
  checkout_pr
  before=$(git -C "$C" rev-parse HEAD)
  run "$PMB" "$C" main
  assert_success
  [ "$(git -C "$C" rev-parse HEAD)" = "$before" ]
}

@test "queue-doc.yml merges a pull request's base into the private checkout before its first bats step" {
  wf="$ROOT/.github/workflows/queue-doc.yml"
  merge=$(grep -m1 -n 'pr-merge-base\.sh private' "$wf" | cut -d: -f1)
  bats=$(grep -m1 -n 'bats-core/bin/bats' "$wf" | cut -d: -f1)
  [ -n "$merge" ] || fail "queue-doc.yml never merges the base: a Forgejo PR head behind main is checked alone (ar-10552)"
  [ "$merge" -lt "$bats" ] || fail "queue-doc.yml merges the base at line $merge, after its first bats step at line $bats"
  grep -qE '^ +if: \$\{\{ github\.base_ref != .. \}\}$' "$wf" || fail "the merge step is not limited to a pull request run (github.base_ref)"
}

@test "a call without both arguments is a usage error" {
  run "$PMB" "$C"
  assert_failure 2
  assert_output --partial usage
}
