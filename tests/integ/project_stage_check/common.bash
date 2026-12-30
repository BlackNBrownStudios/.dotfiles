# shellcheck shell=bash
# project-stage-check runs the Requirements rows of stages.md for a project, and
# project-map-doctor 6c turns its exit into WARN or FAIL. A tiny stages doc stands in for
# the real one, so each test pins one row kind against a real repo and lab dir.
# One file of the setup and fixtures every tests/integ/project_stage_check/*.bats file loads; the old tests/integ/project_stage_check.bats is split by concern so CI shards can spread it.

setup() {
  bats_require_minimum_version 1.5.0
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic

  CHECK="$REPO_ROOT/.local/bin/project-stage-check"
  DOCTOR="$REPO_ROOT/.local/bin/project-map-doctor"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export LAB_FEED_LIB="$REPO_ROOT/.local/lib/lab-feed.sh"
  export AGENT_DIR="$HOME/agent"
  mkdir -p "$AGENT_DIR/plans" "$AGENT_DIR/lessons" "$AGENT_DIR/sessions"
  printf 'draft dev alpha beta prod\n' > "$NOTES_FIXTURE/stages"

  export STAGES_DOC="$HOME/stages.md"
  cat > "$STAGES_DOC" <<'EOF'
# Stages

## Requirements

Enforced from: 2026-11-19

| Stage | Applies | Requirement | Check | Dept |
|---|---|---|---|---|
| draft | base | A lab sheet | `[ -f "$LAB/README.md" ]` | product |
| draft | game | The shared packages | `grep -q blacknbrown "$REPO/Packages/manifest.json"` | engineering |
| dev | base | A README where the project lives | `[ -f README.md ]` | engineering |
| dev | app | An app-only row | `false` | product |
| alpha | base | Plays start to finish | human | product |
| alpha | base | A deploy workflow | not yet: needs the forge API | ops |
| alpha | base | A cell with a \| pipe | `printf 'a\|b' \| grep -q b` | engineering |
| beta | base | A changelog | `[ -f CHANGELOG.md ]` | engineering |

## Elsewhere

| draft | base | A table outside Requirements | `false` | product |

## Departments

| Id | Title | Question | Owns |
| --- | --- | --- | --- |
| product | Product | Is it the thing? | the brief |
| engineering | Engineering | Does it build? | the README |
| ops | Ops | Does it stay up? | the runbook |
EOF

  # A game inside a monorepo: the packages live at the repo root, its README in its folder.
  REPO="$HOME/games"
  mkdir -p "$REPO/Packages" "$REPO/Assets/Games/Shooter"
  printf '{"dependencies":{"com.blacknbrown.core":"1.0.0"}}\n' > "$REPO/Packages/manifest.json"
  printf '# shooter\n' > "$REPO/Assets/Games/Shooter/README.md"
  export PROJECT_MAP_FILE="$HOME/project-map.json"
  jq -n --arg r "$REPO" '{
    paths: {($r): "games-canon"},
    trackers: {
      "games-canon": {system: "board"},
      shooter: {repo: "games-canon", path: "Assets/Games/Shooter", lab: "personal", type: "game"},
      default: {system: "board"}
    }}' > "$PROJECT_MAP_FILE"

  ROOTS="$HOME/vault/personal/projects/current"
  # project-stage-check asks notes for the roots (profiles, then each profile's projects path);
  # project-map-doctor still sources a lab-roots.sh, so it gets a stub naming the same root.
  printf 'personal\n' > "$NOTES_FIXTURE/profiles"
  printf '%s\n' "$ROOTS" > "$NOTES_FIXTURE/path.personal.projects"
  printf 'lab_roots() { printf "%%s\\n" "%s"; }\n' "$ROOTS" > "$HOME/lab-roots.sh"
  export LAB_ROOTS_LIB="$HOME/lab-roots.sh"
  LAB="$ROOTS/shooter"
  mkdir -p "$LAB"
  printf '# shooter\n' > "$LAB/summary.md"
  declare_stage dev
  export STAGE_GATE_TODAY=2026-11-01
  # The row a --file run adds as the agent's, as `notes ptask --owner agent add` prints it.
  printf -- '- [ ] chore(stage): meet the beta stage standard <!-- id:sh-7 -->\n' > "$NOTES_FIXTURE/ptask.agent.added"
}

declare_stage() { printf '# shooter\nVersion: v0.1.0 #%s\n\n## Tasks\n' "$1" > "$LAB/README.md"; }

# -- systems mode: the Criteria rows of systems.md, met/total per system --

write_systems_doc() {
  export SYSTEMS_DOC="$HOME/systems.md"
  cat > "$SYSTEMS_DOC" <<'DOC'
# Systems

## Systems

| System | Applies | What it is |
| --- | --- | --- |
| docs | base | The docs |
| netcode | game | Multiplayer |
| payments | app | Purchases |

## Criteria

| System | Applies | Criterion | Check | Why |
| --- | --- | --- | --- | --- |
| docs | base | A README | `[ -f README.md ]` | first read |
| docs | base | An architecture doc | `[ -f docs/architecture.md ]` | the shape |
| netcode | game | A pipeline that exits early | `ls "$REPO" "$REPO/missing" 2>/dev/null \| grep -q .` | pipefail |
| netcode | game | Plays under lag | human | real players |
| netcode | app | An app-only row inside a game system | `false` | never runs |
| payments | app | Receipts verified | `false` | never runs |
DOC
}

# own <lines>: each row line in them the agent's: `#owner/agent` ahead of its marker, unless it names an owner.
own() { sed -E '/^[ \t]*- \[.\] /{ /#owner\//!{ / <!--/s/ <!--/ #owner\/agent <!--/; / <!--/!s/$/ #owner\/agent/; }; }' <<<"$1"; }

# board <lines>: the agent's rows on the project's sheet, owned (`own`), in place of the ones it had; the human's rows
# stay. board_row <row> writes one row and its parse.
board() {
  local keep
  keep=$(awk '/^- \[.\] / { skip = index($0, "#owner/agent") > 0 } /^[^ \t]/ && !/^- \[.\] / { skip = 0 } !skip' "$LAB/README.md")
  { printf '%s\n' "$keep"; [ -z "$1" ] || own "$1"; } > "$LAB/README.md"
}

# from <check>: the from line a per-row filing left under its row.
from() { printf '  from project-stage-check shooter --file, stages.md #beta, check: `%s`' "$1"; }
