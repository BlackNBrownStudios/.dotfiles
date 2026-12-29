#!/usr/bin/env bats
# project-stage-check, the rows: stage selection, doc helpers, systems.md and the doctor section.
# One of the tests/integ/project_stage_check/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 54 (estimated by test share of the old project_stage_check.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# docs_tree: the game's docs: x.md, a data file that is not a doc, and an ignored doc.
docs_tree() {
  mkdir -p "$REPO/Assets/Games/Shooter/docs"
  printf '# x\n## Rollback\n' > "$REPO/Assets/Games/Shooter/docs/x.md"
  printf '{"zebra": 1}\n' > "$REPO/Assets/Games/Shooter/docs/data.json"
  printf '# ignored\n' > "$REPO/Assets/Games/Shooter/docs/ignored.md"
}

# origin_repo: $REPO as a git repo whose origin/HEAD holds the game's docs, removed from the
# working tree, the shape of a clone that is behind its remote.
origin_repo() {
  docs_tree
  printf 'docs/ignored.md\n' > "$REPO/Assets/Games/Shooter/.gitignore"
  git -C "$REPO" init -q -b main
  git -C "$REPO" add -A && git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm docs
  git clone -q --bare "$REPO" "$HOME/origin.git"
  git -C "$REPO" remote add origin "$HOME/origin.git"
  git -C "$REPO" fetch -q origin && git -C "$REPO" remote set-head origin -a >/dev/null
  rm -r "$REPO/Assets/Games/Shooter/docs"
  cat >> "$STAGES_DOC" <<'EOF2'

## Requirements

| dev | base | A doc on origin | `doc docs/x.md` | engineering |
| dev | base | Its text on origin | `doc_text docs/x.md \| grep -qx '## Rollback'` | ops |
| dev | base | Its path on origin | `doc_files \| grep -qx docs/x.md` | engineering |
| dev | base | A grep on origin | `doc_grep rollback docs` | ops |
| dev | base | A doc nowhere | `doc docs/missing.md` | engineering |
| dev | base | A word only outside the docs | `doc_grep zebra docs` | ops |
| dev | base | An ignored file | `doc_files \| grep -qx docs/ignored.md` | ops |
EOF2
}

@test "the declared stage and every stage below it run, for base and the project's type" {
  run "$CHECK" shooter
  assert_success
  assert_line --index 0 --regexp '^PASS +draft +A lab sheet$'
  assert_line --index 1 --regexp '^PASS +draft +The shared packages$'
  assert_line --index 2 --regexp '^PASS +dev +A README where the project lives$'
  assert_line --index 3 'gate: shooter meets #dev'
  refute_output --partial 'app-only'
  refute_output --partial 'alpha'
  refute_output --partial 'outside Requirements'
}

@test "a predicate runs from the project's own folder in a monorepo, not the repo root" {
  rm "$REPO/Assets/Games/Shooter/README.md"
  printf '# games\n' > "$REPO/README.md"
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +A README where the project lives'
}

@test "human rows are listed, prose rows are TODO, and an escaped pipe stays in its cell" {
  run "$CHECK" shooter --stage alpha
  assert_success
  assert_output --regexp 'HUMAN alpha +Plays start to finish'
  assert_output --regexp 'TODO +alpha +A deploy workflow \(not yet: needs the forge API\)'
  assert_output --regexp 'PASS +alpha +A cell with a \| pipe'
}

@test "a HUMAN or TODO row links the lab evidence naming its stage and exact text; a PASS row and a near miss do not" {
  mkdir -p "$LAB/docs/evidence"
  printf '# drill\n\nStage: alpha\nRequirement: Plays start to finish\n' > "$LAB/docs/evidence/play.md"
  printf 'Stage: alpha\nRequirement: A deploy workflow\n' > "$LAB/docs/evidence/deploy.md"
  printf 'Stage: alpha\nRequirement: Plays start to finish\n' > "$LAB/docs/evidence/play-2.md"
  printf 'Stage: beta\nRequirement: Plays start to finish\n' > "$LAB/docs/evidence/wrong-stage.md"
  printf 'Stage: alpha\nRequirement: Plays start\n' > "$LAB/docs/evidence/prefix.md"
  printf 'Stage: alpha\nRequirement: A cell with a | pipe\n' > "$LAB/docs/evidence/pass.md"
  run "$CHECK" shooter --stage alpha
  assert_success
  assert_output --regexp 'HUMAN alpha +Plays start to finish \(evidence: .*/docs/evidence/play-2\.md, .*/docs/evidence/play\.md\)'
  assert_output --regexp 'TODO +alpha +A deploy workflow \(not yet: needs the forge API\) \(evidence: .*/deploy\.md\)'
  refute_output --partial 'pass.md'
  refute_output --partial 'wrong-stage'
  refute_output --partial 'prefix.md'
  run "$CHECK" shooter --stage alpha --json
  assert_success
  assert_equal "$(jq -c '[.requirements[] | .evidence // [] | map(sub(".*/"; ""))]' <<<"$output")" '[[],[],[],["play-2.md","play.md"],["deploy.md"],[]]'
  assert_equal "$(jq -c '[.met, .human, .todo]' <<<"$output")" '[4,1,1]'
  run "$CHECK" shooter --stage alpha --by-dept
  assert_success
  assert_output --regexp '  HUMAN alpha +Plays start to finish \(evidence: '
}

@test "before the Enforced from date a failing row reports and exits 0" {
  run "$CHECK" shooter --stage beta
  assert_success
  assert_output --regexp 'FAIL +beta +A changelog'
  assert_output --partial 'gate: shooter fails 1 row(s) for #beta (report-only until 2026-11-19)'
}

@test "from the Enforced from date a failing row blocks with exit 1" {
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --stage beta
  assert_failure 1
  assert_output --partial 'gate: shooter fails 1 row(s) for #beta'
  refute_output --partial 'report-only'
}

@test "--json gives the stage, counts, gate and each row, with the text mode's exit" {
  run "$CHECK" shooter --stage alpha --json
  assert_success
  assert_equal "$(jq -c '[.project, .type, .stage, .met, .total, .fail, .human, .todo, .enforced_from, .blocks]' <<<"$output")" \
    '["shooter","game","alpha",4,6,0,1,1,"2026-11-19",false]'
  assert_equal "$(jq -r '.requirements[5] | "\(.stage) \(.result) \(.requirement)"' <<<"$output")" 'alpha PASS A cell with a | pipe'
  assert_equal "$(jq -r '.requirements[4].check' <<<"$output")" 'not yet: needs the forge API'
  refute_output --partial 'gate:'
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --stage beta --json
  assert_failure 1
  assert_equal "$(jq -c '[.fail, .blocks, .requirements[-1].result]' <<<"$output")" '[1,true,"FAIL"]'
}

@test "--by-dept groups each row under its department's title with a met count, in the Departments order" {
  run "$CHECK" shooter --stage alpha --by-dept
  assert_success
  assert_line --index 0 'Product: 1/2 met'
  assert_line --index 1 --regexp '^  PASS +draft +A lab sheet$'
  assert_line --index 2 --regexp '^  HUMAN alpha +Plays start to finish$'
  assert_line --index 3 'Engineering: 3/3 met'
  assert_line --index 7 'Ops: 0/1 met'
  assert_line --index 8 --regexp '^  TODO +alpha +A deploy workflow'
  refute_output --partial 'app-only'
  for flag in --json --systems '--system docs'; do
    # shellcheck disable=SC2086 # one flag and its argument
    run "$CHECK" shooter --by-dept $flag
    assert_failure 2
    assert_output --partial '--by-dept is a stage-mode view and takes only --stage'
  done
}

@test "a Dept cell outside Departments, an empty one or a missing column exits 2 and names the row" {
  sed -i 's/^\(| draft | base | A lab sheet | .*| \)product |$/\1sales |/' "$STAGES_DOC"
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'the Requirements row "A lab sheet" names Dept "sales"'
  run "$CHECK" --requirements
  assert_failure 2
  sed -i 's/^\(| draft | base | A lab sheet | .*| \)sales |$/\1 |/' "$STAGES_DOC"
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'names Dept ""'
  sed -i 's/^\(| draft | base | A lab sheet | [^|]* |\).*$/\1/' "$STAGES_DOC"
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'names Dept ""'
}

@test "--json carries each row's dept, and every row of the shipped stages.md names a known one" {
  run "$CHECK" shooter --stage alpha --json
  assert_equal "$(jq -r '[.requirements[].dept] | join(" ")' <<<"$output")" 'product engineering engineering product ops engineering'
  run bash -c '"$0" --requirements --json | jq -r "[.requirements[].dept] | unique | join(\" \")"' "$CHECK"
  assert_output 'engineering ops product'
  # NEGATIVE CONTROL: the real doc exits 2 when any row names a dept its Departments table lacks.
  STAGES_DOC="$REPO_ROOT/.local/src/docs/stages.md" run "$CHECK" --requirements --json
  assert_success
  assert_equal "$(jq '[.requirements[] | select(.dept == null or .dept == "")] | length' <<<"$output")" 0
}

@test "--requirements --json carries the Departments table, and a reworded requirement keeps its dept" {
  run "$CHECK" --requirements --json
  assert_success
  assert_equal "$(jq -c '.departments' <<<"$output")" '[{"id":"product","title":"Product","question":"Is it the thing?","owns":"the brief"},{"id":"engineering","title":"Engineering","question":"Does it build?","owns":"the README"},{"id":"ops","title":"Ops","question":"Does it stay up?","owns":"the runbook"}]'
  assert_equal "$(jq -r '.requirements[] | select(.requirement == "A lab sheet") | .dept' <<<"$output")" product
  # NEGATIVE CONTROL: rewording the requirement leaves its Dept cell, so the department stays.
  sed -i 's/| A lab sheet |/| A reworded lab sheet |/' "$STAGES_DOC"
  run "$CHECK" --requirements --json
  assert_success
  assert_equal "$(jq -r '.requirements[] | select(.requirement == "A reworded lab sheet") | .dept' <<<"$output")" product
  # The shipped doc carries the nine departments.
  STAGES_DOC="$REPO_ROOT/.local/src/docs/stages.md" run "$CHECK" --requirements --json
  assert_equal "$(jq -r '[.departments[].id] | join(" ")' <<<"$output")" 'product engineering ops design analytics marketing legal support money'
}

@test "doc helpers read the project's folder on origin/HEAD, so a clone behind its remote still passes" {
  origin_repo
  run "$CHECK" shooter
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its text on origin$'
  assert_line --regexp '^PASS +dev +Its path on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  # NEGATIVE CONTROL: a path on neither origin nor disk fails, a word only in a .json is no doc,
  # and an ignored file is not on origin.
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
  assert_line --regexp '^FAIL +dev +A word only outside the docs$'
  assert_line --regexp '^FAIL +dev +An ignored file$'
  refute_output --partial 'no default branch fetched'
}

@test "doc helpers read origin's default branch with no origin/HEAD, as merge_proof_ref finds it" {
  origin_repo
  git -C "$REPO" remote set-head origin -d
  run "$CHECK" shooter
  refute_output --partial 'no default branch fetched'
  assert_line --regexp '^PASS +dev +A doc on origin$'
}

@test "doc helpers read the working tree with no origin, and warn when origin has no default branch fetched" {
  origin_repo
  git -C "$REPO" remote set-head origin -d
  git -C "$REPO" update-ref -d refs/remotes/origin/main
  run "$CHECK" shooter
  assert_output --partial 'its origin remote has no default branch fetched'
  assert_line --regexp '^FAIL +dev +A doc on origin$'
  git -C "$REPO" remote remove origin
  docs_tree
  run "$CHECK" shooter
  refute_output --partial 'no default branch fetched'
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its text on origin$'
  assert_line --regexp '^PASS +dev +Its path on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
  # NEGATIVE CONTROL: the working tree reads lose neither rule; `find .` saw the ignored file.
  assert_line --regexp '^FAIL +dev +A word only outside the docs$'
  assert_line --regexp '^FAIL +dev +An ignored file$'
}

@test "doc helpers read the Forgejo remote a Forgejo-canonical checkout lands on, not only origin (home-config's is forgejo)" {
  origin_repo
  git -C "$REPO" remote rename origin forgejo
  git -C "$REPO" remote set-url forgejo https://forge.test/o/games.git
  export SO_FORGEJO_HOSTS=forge.test
  mkdir -p "$REPO/.forgejo/workflows" && : > "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  run "$CHECK" shooter
  refute_output --partial 'no default branch fetched'
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its text on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
  # An unfetched forgejo remote says so and reads the working tree, which lacks the docs.
  git -C "$REPO" update-ref -d refs/remotes/forgejo/main
  git -C "$REPO" remote set-head forgejo -d
  run "$CHECK" shooter
  assert_output --partial 'its forgejo remote has no default branch fetched'
  assert_line --regexp '^FAIL +dev +A doc on origin$'
  # Marked, but no remote on a listed host: it says so and reads origin, the mirror.
  git -C "$REPO" remote add origin "$HOME/origin.git" && git -C "$REPO" fetch -q origin
  export SO_FORGEJO_HOSTS=other.test
  run "$CHECK" shooter
  assert_output --partial 'none of its remotes is on a host SO_FORGEJO_HOSTS lists'
  assert_line --regexp '^PASS +dev +A doc on origin$'
  # NEGATIVE CONTROL: without the mirror marker the checkout lands on origin; with no origin, the
  # docs only on the forgejo remote are not read.
  git -C "$REPO" remote remove origin
  git -C "$REPO" remote set-url forgejo "$HOME/origin.git" && git -C "$REPO" fetch -q forgejo
  export SO_FORGEJO_HOSTS=forge.test
  rm "$REPO/.forgejo/workflows/mirror-to-github.yaml"
  run "$CHECK" shooter
  refute_output --partial 'none of its remotes'
  assert_line --regexp '^FAIL +dev +A doc on origin$'
}

@test "systems.md: a secret scan in a Forgejo workflow gates PRs, as one in a GitHub workflow does" {
  write_systems_doc
  { sed -n '1,/^## Criteria/p' "$REPO_ROOT/.local/src/docs/systems.md"; printf '\n| System | Applies | Criterion | Check | Why |\n| --- | --- | --- | --- | --- |\n'
    grep -F '| security | base | A secret scan gates' "$REPO_ROOT/.local/src/docs/systems.md"; } > "$SYSTEMS_DOC.new" && mv "$SYSTEMS_DOC.new" "$SYSTEMS_DOC"
  mkdir -p "$REPO/.forgejo/workflows"
  printf 'on: push
' > "$REPO/.forgejo/workflows/checks.yaml"
  run "$CHECK" shooter --system security
  # NEGATIVE CONTROL: a workflow that runs no scan does not pass.
  assert_line --regexp '^FAIL +security +A secret scan gates'
  printf 'jobs:\n  scan:\n    steps:\n      - run: gitleaks git\n' > "$REPO/.forgejo/workflows/checks.yaml"
  run "$CHECK" shooter --system security
  assert_line --regexp '^PASS +security +A secret scan gates'
}

@test "systems.md: the docs index passes only when it names each doc and each subdirectory of the docs tree" {
  write_systems_doc
  { sed -n '1,/^## Criteria/p' "$SYSTEMS_DOC"; printf '\n| System | Applies | Criterion | Check | Why |\n| --- | --- | --- | --- | --- |\n'
    grep -F '| docs | base | A docs index' "$REPO_ROOT/.local/src/docs/systems.md"; } > "$SYSTEMS_DOC.new" && mv "$SYSTEMS_DOC.new" "$SYSTEMS_DOC"
  d="$REPO/Assets/Games/Shooter/docs"
  mkdir -p "$d/operations"
  printf '# arch\n' > "$d/architecture.md"; printf '# deploy\n' > "$d/operations/deploy.md"; printf '{}\n' > "$d/data.json"
  printf '# Docs\n\n- [Architecture](architecture.md)\n' > "$d/README.md"
  run "$CHECK" shooter --system docs
  # NEGATIVE CONTROL: the operations/ tree is in no link.
  assert_line --regexp '^FAIL +docs +A docs index'
  printf -- '- [Deploy](operations/deploy.md)\n' >> "$d/README.md"
  run "$CHECK" shooter --system docs
  assert_line --regexp '^PASS +docs +A docs index'
  rm "$d/README.md"
  run "$CHECK" shooter --system docs
  assert_line --regexp '^FAIL +docs +A docs index'
}

@test "systems.md: repo-wide rows read origin's default branch, so a clone behind its remote passes and an unpushed file does not" {
  write_systems_doc
  { sed -n '1,/^## Criteria/p' "$REPO_ROOT/.local/src/docs/systems.md"; printf '\n| System | Applies | Criterion | Check | Why |\n| --- | --- | --- | --- | --- |\n'
    for r in 'Dependencies pinned by a lockfile' 'A CI workflow in the repo' 'A secret scan gates' 'Automated tests are in the repo' 'The deploy doc says how to roll back'; do
      grep -F "$r" "$REPO_ROOT/.local/src/docs/systems.md"; done; } > "$SYSTEMS_DOC.new" && mv "$SYSTEMS_DOC.new" "$SYSTEMS_DOC"
  mkdir -p "$REPO/.github/workflows" "$REPO/docs/operations" "$REPO/tests"
  printf 'on: pull_request\n' > "$REPO/.github/workflows/ci.yml"
  printf '# gitleaks\n' > "$REPO/.github/SECURITY.md"
  printf '## Rollback\n' > "$REPO/docs/operations/deploy.md"
  printf 'x\n' > "$REPO/tests/a.txt"
  git -C "$REPO" init -q -b main
  git -C "$REPO" add -A && git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm repo
  git clone -q --bare "$REPO" "$HOME/origin.git"
  git -C "$REPO" remote add origin "$HOME/origin.git"
  git -C "$REPO" fetch -q origin && git -C "$REPO" remote set-head origin -a >/dev/null
  # NEGATIVE CONTROL: a lockfile only in the working tree is not on origin.
  printf '{}\n' > "$REPO/Cargo.lock"
  run "$CHECK" shooter --systems
  assert_line --regexp '^FAIL +security +Dependencies pinned by a lockfile'
  assert_line --regexp '^PASS +ci +A CI workflow in the repo'
  # Origin gains the lockfile and the clone does not fetch the checkout up: its tree has lost the rest.
  git clone -q "$HOME/origin.git" "$HOME/other"
  printf '{}\n' > "$HOME/other/Packages/packages-lock.json"
  git -C "$HOME/other" add -A && git -C "$HOME/other" -c user.name=t -c user.email=t@t commit -qm lock && git -C "$HOME/other" push -q origin main
  git -C "$REPO" fetch -q origin
  rm "$REPO/Cargo.lock"
  git -C "$REPO" rm -rq .github docs tests && git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm behind
  run "$CHECK" shooter --systems
  assert_line --regexp '^PASS +security +Dependencies pinned by a lockfile'
  assert_line --regexp '^PASS +security +A secret scan gates'
  assert_line --regexp '^PASS +ci +A CI workflow in the repo'
  assert_line --regexp '^PASS +tests +Automated tests are in the repo'
  assert_line --regexp '^PASS +deploy +The deploy doc says how to roll back'
}

@test "systems.md: repo-wide rows read the working tree with no origin" {
  write_systems_doc
  { sed -n '1,/^## Criteria/p' "$REPO_ROOT/.local/src/docs/systems.md"; printf '\n| System | Applies | Criterion | Check | Why |\n| --- | --- | --- | --- | --- |\n'
    for r in 'The deploy doc says how to roll back' 'A secret scan gates' 'The dedicated server image is named'; do
      grep -F "$r" "$REPO_ROOT/.local/src/docs/systems.md"; done; } > "$SYSTEMS_DOC.new" && mv "$SYSTEMS_DOC.new" "$SYSTEMS_DOC"
  mkdir -p "$REPO/docs/operations" "$REPO/.githooks" "$REPO/config/games"
  run "$CHECK" shooter --systems
  # NEGATIVE CONTROL: with none of the files, every row fails.
  assert_line --regexp '^FAIL +deploy +The deploy doc says how to roll back'
  assert_line --regexp '^FAIL +security +A secret scan gates'
  assert_line --regexp '^FAIL +netcode +The dedicated server image'
  # NEGATIVE CONTROL: "scroll back" is not a rollback.
  printf 'Scroll back up to the logs.\n' > "$REPO/docs/operations/deploy.md"
  run "$CHECK" shooter --systems
  assert_line --regexp '^FAIL +deploy +The deploy doc says how to roll back'
  # Two words, as a doc usually writes it, pass the same as "rollback".
  printf '## Roll back\n' > "$REPO/docs/operations/deploy.md"
  printf 'gitleaks protect\n' > "$REPO/.githooks/pre-commit"
  printf '{"image":"x"}\n' > "$REPO/config/games/shooter.json"
  run "$CHECK" shooter --systems
  assert_line --regexp '^PASS +deploy +The deploy doc says how to roll back'
  assert_line --regexp '^PASS +security +A secret scan gates'
  assert_line --regexp '^PASS +netcode +The dedicated server image'
}

@test "an unknown project, an unknown stage or no declared stage exits 2" {
  run "$CHECK" nobody
  assert_failure 2
  assert_output --partial 'no lab dir and no project-map type for "nobody"'
  run "$CHECK" shooter --stage gold
  assert_failure 2
  assert_output --partial 'unknown stage "gold"'
  printf '# shooter\n' > "$LAB/README.md"
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'declares no stage'
}

@test "a repo the map names but this machine has not cloned is read from a shallow mirror of its forge" {
  origin_repo
  mv "$REPO" "$HOME/moved"
  # With no forge slug there is nothing to fetch it from, so it is not judged.
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'no forgejo or github slug'
  jq '.trackers["games-canon"].github = "o/games"' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  # github.com resolves to the local bare origin, over file:// so --depth applies.
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="url.file://$HOME/origin.git.insteadOf" GIT_CONFIG_VALUE_0=https://github.com/o/games.git
  export STAGE_CHECK_MIRRORS="$HOME/mirrors"
  run "$CHECK" shooter
  refute_output --partial 'not checked out here'
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its text on origin$'
  assert_line --regexp '^PASS +dev +Its path on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
  # NEGATIVE CONTROL: a predicate runs from an empty dir, never the bare mirror, so a working-tree
  # read of the README that is on origin reads as missing.
  assert_line --regexp '^FAIL +dev +A README where the project lives$'
  assert_equal "$(git -C "$HOME/mirrors/games-canon/games" rev-parse --is-shallow-repository)" true
  # Each run fetches, so a doc removed on origin fails on the next run.
  git clone -q "$HOME/origin.git" "$HOME/other"
  git -C "$HOME/other" rm -q Assets/Games/Shooter/docs/x.md && git -C "$HOME/other" -c user.name=t -c user.email=t@t commit -qm rm && git -C "$HOME/other" push -q origin main
  run "$CHECK" shooter
  assert_line --regexp '^FAIL +dev +A doc on origin$'
  # A failed fetch is not judged from the mirror it left.
  rm -rf "$HOME/origin.git"
  run "$CHECK" shooter
  assert_failure 2
  assert_output --partial 'the fetch of https://github.com/o/games.git'
}

@test "a missing project folder reports stage gaps without borrowing repo or lab files" {
  mv "$REPO/Assets/Games/Shooter" "$HOME/moved"
  printf '# repo\n' > "$REPO/README.md"
  run "$CHECK" shooter --json
  assert_success
  assert_equal "$(jq -c '[.met, .fail, (.requirements | map(.result))]' <<<"$output")" \
    '[2,1,["PASS","PASS","FAIL"]]'
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --json
  assert_failure 1
  assert_equal "$(jq -c '[.fail, .blocks]' <<<"$output")" '[1,true]'
}

@test "with no repo a repo-file row reads as missing, never as the lab sheet" {
  jq '.trackers.shooter = {lab: "personal", type: "game"}' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.t"
  mv "$PROJECT_MAP_FILE.t" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter
  assert_output --regexp 'PASS +draft +A lab sheet'
  assert_output --regexp 'FAIL +dev +A README where the project lives'
}

# -- the doctor's 6c, which runs the checker for every lab project --
@test "doctor: a project that meets its stage passes" {
  run "$DOCTOR" "$PROJECT_MAP_FILE"
  assert_output --partial 'PASS  all 1 lab projects declare a stage and meet it'
}

@test "doctor: a failing row warns in the report-only window and names the stage it is at" {
  declare_stage beta
  run "$DOCTOR" "$PROJECT_MAP_FILE"
  assert_output --partial 'WARN  lab project "shooter" fails 1 row(s) of #beta (at beta); see: project-stage-check shooter'
}

@test "doctor: a failing row fails once the gate is enforced" {
  declare_stage beta
  STAGE_GATE_TODAY=2026-11-19 run "$DOCTOR" "$PROJECT_MAP_FILE"
  assert_failure
  assert_output --partial 'FAIL  lab project "shooter" fails 1 row(s) of #beta (at beta)'
}

@test "doctor: a project with no stage warns and names the command that sets one" {
  printf '# shooter\n' > "$LAB/README.md"
  run "$DOCTOR" "$PROJECT_MAP_FILE"
  assert_output --partial 'lab project "shooter" declares no stage'
}

@test "doctor: a project the checker cannot judge is SKIP, and the section does not PASS" {
  mv "$REPO" "$HOME/moved"
  run "$DOCTOR" "$PROJECT_MAP_FILE"
  assert_output --partial 'SKIP  project-stage-check could not run for "shooter"'
  refute_output --partial 'declare a stage and meet it'
}

@test "systems: rows run for base and the type, with met/total per system, and a FAIL exits 1" {
  write_systems_doc
  run "$CHECK" shooter --systems
  assert_failure 1
  assert_line --index 0 --regexp '^PASS +docs +A README$'
  assert_line --index 1 --regexp '^FAIL +docs +An architecture doc$'
  assert_line --index 2 --regexp '^PASS +netcode +A pipeline that exits early$'
  assert_line --index 3 --regexp '^HUMAN +netcode +Plays under lag$'
  assert_line --index 4 'systems: shooter: docs 1/2, netcode 1/2'
  refute_output --partial 'app-only'
  refute_output --partial 'payments'
}

@test "systems: a missing project folder still evaluates repository criteria and emits JSON" {
  write_systems_doc
  mv "$REPO/Assets/Games/Shooter" "$HOME/moved"
  printf '# repo\n' > "$REPO/README.md"
  mkdir -p "$REPO/docs"
  printf '# arch\n' > "$REPO/docs/architecture.md"
  run "$CHECK" shooter --systems --json
  assert_failure 1
  assert_equal "$(jq -c '[.met, .total, [.systems[] | [.id, .met, .fail, .human]]]' <<<"$output")" \
    '[1,4,[["docs",0,2,0],["netcode",1,0,1]]]'
}

@test "systems: a project missing docs/architecture.md fails the docs criterion, and adding it passes" {
  write_systems_doc
  run "$CHECK" shooter --system docs
  assert_failure 1
  assert_output --regexp 'FAIL +docs +An architecture doc'
  mkdir -p "$REPO/Assets/Games/Shooter/docs"
  printf '# arch\n' > "$REPO/Assets/Games/Shooter/docs/architecture.md"
  run "$CHECK" shooter --system docs
  assert_success
  assert_line 'systems: shooter: docs 2/2'
}

@test "systems: --json gives met, total and each row per system" {
  write_systems_doc
  run "$CHECK" shooter --systems --json
  assert_failure 1
  assert_equal "$(jq -c '[.project, .type, .met, .total]' <<<"$output")" '["shooter","game",2,4]'
  assert_equal "$(jq -c '[.systems[] | [.id, .met, .total, .fail, .human, .todo]]' <<<"$output")" '[["docs",1,2,1,0,0],["netcode",1,2,0,1,0]]'
  assert_equal "$(jq -r '.systems[0].criteria[1] | "\(.result) \(.criterion)"' <<<"$output")" 'FAIL An architecture doc'
}

# na <json>: set shooter's not_applicable marks in the project map.
na() { jq --argjson m "$1" '.trackers.shooter.not_applicable = $m' "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"; }

@test "systems: a row the project marks not applicable is N/A with its why and until, outside met and total" {
  write_systems_doc
  na '[{"system":"docs","criterion":"An architecture doc","why":"no docs tree","until":"the first doc"}]'
  run "$CHECK" shooter --systems
  assert_success
  assert_line --index 1 --regexp '^N/A +docs +An architecture doc \(not applicable: no docs tree; until: the first doc\)$'
  assert_line 'systems: shooter: docs 1/1, netcode 1/2'
  run "$CHECK" shooter --systems --json
  assert_success
  assert_equal "$(jq -c '[.met, .total, [.systems[] | [.id, .met, .total, .fail, .na]]]' <<<"$output")" '[2,3,[["docs",1,1,0,1],["netcode",1,2,0,0]]]'
  assert_equal "$(jq -c '.systems[0].criteria[1] | [.result, .why, .until]' <<<"$output")" '["N/A","no docs tree","the first doc"]'
}

@test "systems: a mark with no until exits 2; one naming no system or no row warns and is ignored, so the row FAILs" {
  write_systems_doc
  na '[{"system":"docs","criterion":"An architecture doc","why":"no docs tree"}]'
  run "$CHECK" shooter --systems
  assert_failure 2
  assert_output --partial 'a not_applicable entry needs system, criterion, why and until'
  na '[{"system":"docs","criterion":"An architecture doc","why":"two\tcells","until":"the first doc"}]'
  run "$CHECK" shooter --systems
  assert_failure 2
  na '[{"system":"docs","criterion":"A reworded doc","why":"w","until":"u"},{"system":"dcos","criterion":"An architecture doc","why":"w","until":"u"}]'
  run "$CHECK" shooter --systems
  assert_failure 1
  assert_output --regexp 'FAIL +docs +An architecture doc'
  assert_output --partial '"shooter" marks "docs: A reworded doc" not applicable, but no Criteria row that applies to it has that text'
  assert_output --partial '"shooter" marks "dcos: An architecture doc" not applicable, but "dcos" is no system'
  # NEGATIVE CONTROL: --system runs only its own system, so a docs mark is not checked there.
  run "$CHECK" shooter --system netcode
  assert_success
  refute_output --partial 'A reworded doc'
}

@test "systems: a marked row whose check now passes reads PASS and says to delete the stale mark" {
  write_systems_doc
  na '[{"system":"docs","criterion":"A README","why":"w","until":"u"}]'
  run "$CHECK" shooter --system docs
  assert_failure 1
  assert_output --regexp 'PASS +docs +A README'
  assert_output --partial '"shooter" marks "docs: A README" not applicable, but its check now passes: delete the mark'
}

@test "systems: an unknown system, one that does not apply, or a Criteria row naming no system exits 2" {
  write_systems_doc
  run "$CHECK" shooter --system nope
  assert_failure 2
  assert_output --partial 'unknown system "nope" (want: docs netcode payments)'
  run "$CHECK" shooter --system payments
  assert_failure 2
  assert_output --partial 'system "payments" does not apply to "shooter", which takes: base game store'
  printf '| ghost | base | A row with no system | `true` | none |\n' >> "$SYSTEMS_DOC"
  run "$CHECK" shooter --systems
  assert_failure 2
  assert_output --partial 'a Criteria row names unknown system "ghost"'
}

@test "systems: --list prints the doc systems for base and the type, then the project's own" {
  write_systems_doc
  run "$CHECK" shooter --list
  assert_success
  assert_line --index 0 "$(printf 'docs\tdoc\t\tThe docs')"
  assert_line --index 1 "$(printf 'netcode\tdoc\t\tMultiplayer')"
  refute_output --partial 'payments'
  jq '.trackers.shooter.systems = {netcode: {aliases: ["mp", "lobby"]}, dispatch: {is: "The queue", aliases: ["queue"]}}' \
    "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter --list
  assert_success
  assert_line --index 1 "$(printf 'netcode\tdoc\tmp,lobby\tMultiplayer')"
  assert_line --index 2 "$(printf 'dispatch\town\tqueue\tThe queue')"
  run "$CHECK" shooter --list --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.id, .source, (.aliases | length)]]' <<<"$output")" '[["docs","doc",0],["netcode","doc",2],["dispatch","own",1]]'
}

@test "systems: an own entry cannot pull in another type's system or reuse an alias, --list needs no checkout, and takes no --file" {
  write_systems_doc
  setmap() { jq ".trackers.shooter.systems = $1" "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"; }
  setmap '{payments: {aliases: ["iap"]}}'
  run "$CHECK" shooter --list
  assert_failure 2
  assert_output --partial 'payments does not apply to a game project'
  setmap '{netcode: {aliases: ["queue"]}, dispatch: {is: "The queue", aliases: ["queue"]}}'
  run "$CHECK" shooter --list
  assert_failure 2
  assert_output --partial 'an alias names two systems or is itself a system id: queue'
  setmap '{dispatch: {is: "The queue", aliases: ["docs"]}}'
  run "$CHECK" shooter --list
  assert_failure 2
  assert_output --partial 'is itself a system id: docs'
  setmap '{dispatch: {is: "The queue", aliases: ["queue"]}}'
  mv "$REPO" "$HOME/gone"
  run "$CHECK" shooter --list
  assert_success
  assert_line --index 2 "$(printf 'dispatch\town\tqueue\tThe queue')"
  run "$CHECK" shooter --list --file
  assert_failure 2
  assert_output --partial '--list takes only --json'
}

@test "systems: a malformed own entry exits 2 and names it, never an empty list" {
  write_systems_doc
  for bad in '{netcode: "mp"}' '{netcode: {aliases: "mp"}}' '{Dispatch: {is: "x"}}' '"dispatch"'; do
    jq ".trackers.shooter.systems = $bad" "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
    run "$CHECK" shooter --list
    assert_failure 2
    assert_output --partial 'cannot read the systems of "shooter"'
  done
  jq '.trackers.shooter.systems = {dispatch: {aliases: ["queue"]}}' "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter --list
  assert_failure 2
  assert_output --partial 'own systems need an "is" line: dispatch'
}

@test "a stage row can require a system by calling the checker, so the predicate lives in one doc" {
  write_systems_doc
  cat >> "$STAGES_DOC" <<'EOF2'

## Requirements

| dev | base | The docs system meets its criteria | `project-stage-check "$NAME" --system docs` | engineering |
EOF2
  mkdir -p "$HOME/bin"; ln -s "$CHECK" "$HOME/bin/project-stage-check"
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +The docs system meets its criteria'
  mkdir -p "$REPO/Assets/Games/Shooter/docs"
  printf '# arch\n' > "$REPO/Assets/Games/Shooter/docs/architecture.md"
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter
  assert_output --regexp 'PASS +dev +The docs system meets its criteria'
}

# stage_row_real: the real dev typecheck, lint and test row (applies narrowed to base) as the only row.
stage_row_real() {
  { printf '# Stages\n\n## Requirements\n\n| Stage | Applies | Requirement | Check | Dept |\n|---|---|---|---|---|\n'
    grep -m1 'Typecheck, lint and unit tests' "$REPO_ROOT/.local/src/docs/stages.md" | sed 's/| app |/| base |/'
    printf '\n## Departments\n\n| Id | Title | Question | Owns |\n| --- | --- | --- | --- |\n| engineering | Engineering | Does it build? | the README |\n'
  } > "$STAGES_DOC"
}

@test "the dev typecheck, lint and test row accepts each language's own runner" {
  stage_row_real
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +Typecheck, lint and unit tests'

  printf '{"scripts":{"typecheck":"tsc","lint":"eslint .","test":"vitest"}}\n' > "$REPO/package.json"
  run "$CHECK" shooter
  assert_output --regexp 'PASS +dev +Typecheck, lint and unit tests'
  printf '{"scripts":{"lint":"eslint .","test":"vitest"}}\n' > "$REPO/package.json"
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +Typecheck, lint and unit tests'
  rm "$REPO/package.json"

  printf '[tool.ruff]\n[tool.pytest.ini_options]\n' > "$REPO/pyproject.toml"
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +Typecheck, lint and unit tests'
  printf '[tool.ruff]\n[tool.pytest.ini_options]\n[tool.mypy]\n' > "$REPO/pyproject.toml"
  run "$CHECK" shooter
  assert_output --regexp 'PASS +dev +Typecheck, lint and unit tests'
  printf '[tool.ruff]\n[tool.pytest.ini_options]\n[tool.ty.rules]\n' > "$REPO/pyproject.toml"
  run "$CHECK" shooter
  assert_output --regexp 'PASS +dev +Typecheck, lint and unit tests'
  rm "$REPO/pyproject.toml"

  mkdir -p "$REPO/app/src/test"
  touch "$REPO/gradlew" "$REPO/app/src/test/A.kt"
  printf 'plugins { alias(libs.plugins.android.application) }\n' > "$REPO/app/build.gradle.kts"
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +Typecheck, lint and unit tests'
  printf 'android-application = { id = "com.android.application", version = "8" }\n' > "$REPO/libs.versions.toml"
  run "$CHECK" shooter
  assert_output --regexp 'PASS +dev +Typecheck, lint and unit tests'
  rm -r "$REPO/app/src/test"
  run "$CHECK" shooter
  assert_output --regexp 'FAIL +dev +Typecheck, lint and unit tests'
}

@test "a project's docs key moves the doc helpers off its code folder: repo root, on origin and in the working tree" {
  origin_repo
  # The docs sit at the repo root, the game folder holds none: the shape of a playground game.
  git -C "$REPO" rm -rq Assets/Games/Shooter/docs
  mkdir -p "$REPO/docs"
  printf '# x\n## Rollback\n' > "$REPO/docs/x.md"
  git -C "$REPO" add docs && git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm rootdocs
  git -C "$REPO" push -q origin HEAD:main
  git -C "$REPO" fetch -q origin
  run "$CHECK" shooter
  assert_line --regexp '^FAIL +dev +A doc on origin$'
  jq '.trackers.shooter.docs = "."' "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its text on origin$'
  assert_line --regexp '^PASS +dev +Its path on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  # NEGATIVE CONTROL: the key moves only where docs are read; a missing doc still fails.
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
  # The same rows read the working tree with no origin.
  git -C "$REPO" remote remove origin
  run "$CHECK" shooter
  assert_line --regexp '^PASS +dev +A doc on origin$'
  assert_line --regexp '^PASS +dev +Its path on origin$'
  assert_line --regexp '^PASS +dev +A grep on origin$'
  assert_line --regexp '^FAIL +dev +A doc nowhere$'
}
