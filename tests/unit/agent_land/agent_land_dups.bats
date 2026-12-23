#!/usr/bin/env bats
# dups gate (gate/tree.rs, ar-9115): a dotfiles PR adds no line that restates another home's instruction.
# Real git over a sandbox repo; skill-drift is a stub that logs its arguments and prints the pairs a test
# serves, so these cases pin the gate: which repos it reads, the files it scores, and that only a pair
# whose line on the PR's side is one the PR added stops the landing.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  T=$BATS_TEST_TMPDIR
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
  git init -q --bare -b main "$T/pub.git"
  git clone -q "$T/pub.git" "$T/pub" 2>/dev/null
  mkdir -p "$T/pub/skills/a" "$T/pub/skills/b"
  printf '# a\nold line one\nold line two\n' >"$T/pub/skills/a/SKILL.md"
  printf '# b\n' >"$T/pub/skills/b/SKILL.md"
  echo 'x=1' >"$T/pub/tool.sh"
  git -C "$T/pub" add -A && git -C "$T/pub" commit -qm base && git -C "$T/pub" push -q origin main 2>/dev/null
  git -C "$T/pub" checkout -qb pr-42
  TOP=$(git -C "$T/pub" rev-parse --show-toplevel)
  echo '{"items":[]}' >"$T/drift.json"
  echo 0 >"$T/drift.rc"
  cat >"$T/skill-drift" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$T/drift.calls"
[ ! -f "$T/drift.err" ] || cat "$T/drift.err" >&2
cat "$T/drift.json"
exit "$(cat "$T/drift.rc")"
EOF
  chmod +x "$T/skill-drift"
}

# land [pr_ref]: dups gate as agent-land calls it, from the PR's checkout, under its errexit and pipefail.
# The sandbox repo stands in for the stowed public checkout (STOWED overrides it); the entry's lib/dotfiles-repos.sh sets PUB_STOWED and PRIV_STOWED, so the stand-ins are put back after it.
land() {
  cd "$T/pub"
  T=$T SKILL_DRIFT=$T/skill-drift PUB_STOWED=${STOWED-$T/pub} PRIV_STOWED=$T/none bash -c 'set -eo pipefail
    . "$0/../../../lib/scratch.sh"; scratch_open agent-land || exit 1
    pub=$PUB_STOWED priv=$PRIV_STOWED; . "$0/../agent-land"; PUB_STOWED=$pub PRIV_STOWED=$priv
    dry=1 pr=42 pr_ref=$1 item=ar-x remote=origin base=main
    gate_op dups' "$REPO_ROOT/.local/src/agent-land/lib" "${1:-BlackNBrownStudios/.dotfiles#42}"
}

# pair <file a> <line a> <file b> <line b>: the scorer reports one pair, exit 1
pair() {
  jq -nc --arg a "$1" --argjson la "$2" --arg b "$3" --argjson lb "$4" \
    '{pairs: 1, items: [{a: {file: $a, line: $la, home: "skill"}, b: {file: $b, line: $lb, home: "skill"}, winner: "pick"}]}' >"$T/drift.json"
  echo 1 >"$T/drift.rc"
}

@test "a repo that is not a dotfiles one is not scored" {
  printf 'a restated line\n' >>"$T/pub/skills/b/SKILL.md" && git -C "$T/pub" commit -qam add
  run land o/r#42
  assert_success
  assert_output ''
  [ ! -e "$T/drift.calls" ]
}

@test "a PR that adds no doc line is not scored" {
  echo 'x=2' >>"$T/pub/tool.sh" && git -C "$T/pub" commit -qam code
  run land
  assert_success
  assert_output 'dups: no doc line added'
  [ ! -e "$T/drift.calls" ]
}

@test "every doc the PR adds a line to is scored, each by --file" {
  printf 'new in b\n' >>"$T/pub/skills/b/SKILL.md"
  printf '# c\n' >"$T/pub/skills/c.md"
  echo 'x=2' >>"$T/pub/tool.sh"
  git -C "$T/pub" add -A && git -C "$T/pub" commit -qm docs
  run land o/.dotfiles-private#42
  assert_success
  assert_output 'dups: no added line restates another home'
  run cat "$T/drift.calls"
  assert_output "--dups --json --file $TOP/skills/b/SKILL.md --file $TOP/skills/c.md"
}

@test "two lines the PR adds that restate each other stop the landing, naming both" {
  printf 'the same line\n' >>"$T/pub/skills/a/SKILL.md"
  printf 'the same line\n' >>"$T/pub/skills/b/SKILL.md"
  git -C "$T/pub" commit -qam twice
  pair "$TOP/skills/a/SKILL.md" 4 "$TOP/skills/b/SKILL.md" 2
  run land
  assert_failure 1
  assert_output --partial "agent-land: dups failed: $TOP/skills/a/SKILL.md:4 restates $TOP/skills/b/SKILL.md:2. Nothing merged: keep the fact in its one home"
}

@test "an added line restating one main already has stops it; the side the PR added is named first" {
  printf 'restates old line two\n' >>"$T/pub/skills/b/SKILL.md" && git -C "$T/pub" commit -qam restate
  pair "$TOP/skills/a/SKILL.md" 3 "$TOP/skills/b/SKILL.md" 2
  run land
  assert_failure 1
  assert_output --partial "dups failed: $TOP/skills/b/SKILL.md:2 restates $TOP/skills/a/SKILL.md:3."
}

@test "negative control: a pair main already had, on lines the PR did not add, does not block it" {
  printf 'an unrelated line\n' >>"$T/pub/skills/a/SKILL.md" && git -C "$T/pub" commit -qam other
  pair "$TOP/skills/a/SKILL.md" 3 "$TOP/skills/b/SKILL.md" 1
  run land
  assert_success
  assert_output 'dups: no added line restates another home'
}

@test "a scorer that cannot run refuses, never passes unchecked" {
  printf 'a line\n' >>"$T/pub/skills/a/SKILL.md" && git -C "$T/pub" commit -qam line
  echo 'skill-drift --dups: no homes file' >"$T/drift.json"
  echo 2 >"$T/drift.rc"
  run land
  assert_failure 1
  assert_output --partial 'dups failed: skill-drift --dups could not score the change (exit 2)'
}

@test "a plain clone that is not the stowed checkout or a worktree of it refuses: its docs would read as unscored" {
  printf 'a line\n' >>"$T/pub/skills/a/SKILL.md" && git -C "$T/pub" commit -qam line
  STOWED=$T/elsewhere run land
  assert_failure 1
  assert_output --partial "dups failed: $TOP is neither $T/elsewhere, $T/none nor a worktree of one"
  [ ! -e "$T/drift.calls" ]
}

@test "a worktree of the stowed checkout is scored" {
  git -C "$T/pub" worktree add -q "$T/wt" -b wt-42 pr-42
  printf 'a line\n' >>"$T/wt/skills/a/SKILL.md" && git -C "$T/wt" commit -qam line
  WT=$(git -C "$T/wt" rev-parse --show-toplevel)
  cd "$T/wt"
  T=$T SKILL_DRIFT=$T/skill-drift PUB_STOWED=$T/pub PRIV_STOWED=$T/none run bash -c 'set -eo pipefail
    . "$0/../../../lib/scratch.sh"; scratch_open agent-land || exit 1; pub=$PUB_STOWED priv=$PRIV_STOWED; . "$0/../agent-land"; PUB_STOWED=$pub PRIV_STOWED=$priv
    dry=1 pr=42 pr_ref=o/.dotfiles#42 item=ar-x remote=origin base=main
    gate_op dups' "$REPO_ROOT/.local/src/agent-land/lib"
  assert_success
  run cat "$T/drift.calls"
  assert_output "--dups --json --file $WT/skills/a/SKILL.md"
}

@test "a moved doc adds only the lines it changed, so a pair it carries from main does not block the move" {
  git -C "$T/pub" mv skills/a/SKILL.md skills/b/moved.md && git -C "$T/pub" commit -qm move
  pair "$TOP/skills/b/moved.md" 3 "$TOP/skills/b/SKILL.md" 1
  run land
  assert_success
  assert_output 'dups: no doc line added'
}

@test "a doc whose name has a space is scored under its own path" {
  printf '# n\nthe line\n' >"$T/pub/skills/my notes.md" && git -C "$T/pub" add -A && git -C "$T/pub" commit -qm spaced
  pair "$TOP/skills/my notes.md" 2 "$TOP/skills/a/SKILL.md" 2
  run land
  assert_failure 1
  assert_output --partial "dups failed: $TOP/skills/my notes.md:2 restates $TOP/skills/a/SKILL.md:2."
}

@test "a warning the scorer prints on stderr does not spoil its JSON" {
  printf 'a line\n' >>"$T/pub/skills/a/SKILL.md" && git -C "$T/pub" commit -qam line
  echo 'SyntaxWarning: something' >"$T/drift.err"
  run land
  assert_success
  assert_output --partial 'dups: no added line restates another home'
}
