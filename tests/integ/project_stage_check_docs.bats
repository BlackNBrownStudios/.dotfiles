#!/usr/bin/env bats
# The `docs` rows of systems.md that hold the repo doc shape (layout.md "Doc files"): each runs the
# real row from project-stage-check on a throwaway repo, and each case flips one file so the row
# must change.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  CHECK="$REPO_ROOT/.local/bin/project-stage-check"
  export LAB_FEED_LIB="$REPO_ROOT/.local/lib/lab-feed.sh"
  export PROJECT_MAP_FILE="$HOME/project-map.json"
  printf '{"paths":{},"trackers":{"default":{"system":"board"}}}\n' > "$PROJECT_MAP_FILE"
}

# The repo doc shape rows of systems.md (layout.md "Doc files"), the real rows, run on a repo whose
# root is the project's root. Each case flips one file and the same row must change.
doc_shape_repo() {
  PLAIN="$HOME/plain"
  mkdir -p "$PLAIN"
  git -C "$PLAIN" init -q -b main
  jq --arg r "$PLAIN" '.paths[$r] = "plain-canon" | .trackers["plain-canon"] = {system: "board"}
    | .trackers.plain = {repo: "plain-canon", lab: "personal", type: "app"}' \
    "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  export SYSTEMS_DOC="$HOME/systems.md"
  { sed -n '1,/^## Criteria/p' "$REPO_ROOT/.local/src/docs/systems.md"
    printf '\n| System | Applies | Criterion | Check | Why |\n| --- | --- | --- | --- | --- |\n'
    for p in "$@"; do grep -F "| docs | base | $p" "$REPO_ROOT/.local/src/docs/systems.md"; done; } > "$SYSTEMS_DOC"
}

shape() { run "$CHECK" plain --system docs; }

@test "doc shape: root AGENTS.md and CLAUDE.md pass only under the budget in budget.conf" {
  doc_shape_repo 'Root `AGENTS.md` and `CLAUDE.md` are each under'
  printf '# rules\n' > "$PLAIN/AGENTS.md"
  shape
  assert_line --regexp '^PASS +docs +Root .AGENTS.md. and .CLAUDE.md. are each under'
  max="$(sed -n 's/^CONTEXT_BUDGET_REPO=//p' "$REPO_ROOT/.config/context-budget/budget.conf")"
  head -c "$((max + 1))" /dev/zero | tr '\0' x > "$PLAIN/AGENTS.md"
  shape
  assert_line --regexp '^FAIL +docs +Root .AGENTS.md. and .CLAUDE.md. are each under'
  head -c "$max" /dev/zero | tr '\0' x > "$PLAIN/AGENTS.md"
  head -c "$((max + 1))" /dev/zero | tr '\0' x > "$PLAIN/CLAUDE.md"
  shape
  assert_line --regexp '^FAIL +docs +Root .AGENTS.md. and .CLAUDE.md. are each under'
  head -c "$max" /dev/zero | tr '\0' x > "$PLAIN/CLAUDE.md"
  shape
  assert_line --regexp '^PASS +docs +Root .AGENTS.md. and .CLAUDE.md. are each under'
}

@test "doc shape: an AGENTS.md needs a CLAUDE.md that imports it, a copy of it fails" {
  doc_shape_repo 'A root `AGENTS.md` comes with'
  shape
  assert_line --regexp '^PASS +docs +A root .AGENTS.md. comes with'
  printf '# rules\n' > "$PLAIN/AGENTS.md"
  shape
  assert_line --regexp '^FAIL +docs +A root .AGENTS.md. comes with'
  cp "$PLAIN/AGENTS.md" "$PLAIN/CLAUDE.md"
  shape
  assert_line --regexp '^FAIL +docs +A root .AGENTS.md. comes with'
  printf '@AGENTS.md\n\n- Claude only\n' > "$PLAIN/CLAUDE.md"
  shape
  assert_line --regexp '^PASS +docs +A root .AGENTS.md. comes with'
}

@test "doc shape: a README that only says the word standards fails, a file of 15 rules fails, a link or a short file passes" {
  doc_shape_repo 'A standards file of under 15 rules'
  printf '# plain\n\nOur standards are high.\n' > "$PLAIN/README.md"
  shape
  assert_line --regexp '^FAIL +docs +A standards file of under 15 rules'
  mkdir -p "$PLAIN/docs"
  for i in $(seq 15); do printf -- '- rule %s. Why: a reason\n' "$i"; done > "$PLAIN/docs/standards.md"
  shape
  assert_line --regexp '^FAIL +docs +A standards file of under 15 rules'
  sed -i '1d' "$PLAIN/docs/standards.md"
  shape
  assert_line --regexp '^PASS +docs +A standards file of under 15 rules'
  rm "$PLAIN/docs/standards.md"
  printf '# plain\n\nRules: [standards](/home/u/.local/src/docs/standards.md)\n' > "$PLAIN/README.md"
  shape
  assert_line --regexp '^PASS +docs +A standards file of under 15 rules'
  # The two standards files this repo ships hold the line the check draws for every project.
  local own
  for own in standards skills; do
    { echo '# own'; grep -E '^(- |[0-9]+\. )' "$REPO_ROOT/.local/src/docs/$own.md"; } > "$PLAIN/docs/standards.md"
    shape
    assert_line --regexp '^PASS +docs +A standards file of under 15 rules'
  done
}

@test "doc shape: a troubleshooting heading in the README or a doc passes, none fails" {
  doc_shape_repo 'A troubleshooting section'
  printf '# plain\n\nIt works.\n' > "$PLAIN/README.md"
  shape
  assert_line --regexp '^FAIL +docs +A troubleshooting section'
  printf '# plain\n\n## Troubleshooting\n\n| Symptom | Fix |\n' > "$PLAIN/README.md"
  shape
  assert_line --regexp '^PASS +docs +A troubleshooting section'
  printf '# plain\n' > "$PLAIN/README.md"
  mkdir -p "$PLAIN/docs"; printf '# Ops\n\n### Troubleshooting\n' > "$PLAIN/docs/ops.md"
  shape
  assert_line --regexp '^PASS +docs +A troubleshooting section'
}

@test "doc shape: a project that is a submodule checkout is scored on its own tree, not its parent's" {
  doc_shape_repo 'A troubleshooting section'
  SUB="$PLAIN/sub"
  printf '# parent\n\n## Troubleshooting\n' > "$PLAIN/README.md"
  git -C "$PLAIN" add -A && git -C "$PLAIN" -c user.name=t -c user.email=t@t commit -qm parent
  git init -q -b main --separate-git-dir "$HOME/subgit" "$SUB"
  [ -f "$SUB/.git" ]
  printf '# child\n' > "$SUB/README.md"
  jq --arg r "$SUB" '.paths[$r] = "sub-canon" | .trackers["sub-canon"] = {system: "board"}
    | .trackers.subproj = {repo: "sub-canon", lab: "personal", type: "app"}' \
    "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  run "$CHECK" subproj --system docs
  assert_line --regexp '^FAIL +docs +A troubleshooting section'
  printf '# child\n\n## Troubleshooting\n' > "$SUB/README.md"
  run "$CHECK" subproj --system docs
  assert_line --regexp '^PASS +docs +A troubleshooting section'
}
