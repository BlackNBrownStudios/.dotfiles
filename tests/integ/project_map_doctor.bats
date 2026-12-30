#!/usr/bin/env bats
# project-map-doctor: referential integrity for the registry.
#
# Nothing validated project-map.json until now, and the cost was four projects
# (notes-cockpit, gsuite-comms, boot-runtime-admin, media_player_fleet) that existed only
# as a `<!-- canonical: NAME -->` marker in ~/.notes and appeared nowhere in the map.
# `resolve_project_name` cannot return those strings, so the marker was minting names the
# registry had never heard of -- which is how ~/.agent/plans/notes-cockpit exists.
#
# Every check below pins a failure that is SILENT in production: a name that resolves to
# nothing returns zero rows, and zero rows reads exactly like "no work". Each test is
# therefore written as its own negative control -- it breaks one thing and asserts the
# doctor both fails AND names the offender, because a validator that fails without saying
# why is only marginally better than one that stays quiet.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  DOCTOR="$REPO_ROOT/.local/bin/project-map-doctor"
  MAP="$HOME/project-map.json"
  export AGENT_DIR="$HOME/agent"
  mkdir -p "$AGENT_DIR/plans" "$AGENT_DIR/lessons" "$AGENT_DIR/sessions"
  # The doctor reads the key list from project-name.sh; the worktree's copy, not the stow.
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  # sandbox_init redirects HOME, so ~/.config/shared-hooks/lab-roots.sh is absent and the
  # lab check SKIPs. That is deliberate: the private overlay must not leak into the suite.
}

# write_map <json> -- the whole map, so each test states exactly the shape it is pinning.
write_map() { cat > "$MAP"; }

# A registry with one repo, one app, one other spelling, one forge slug, one repo-relation.
# Everything resolves.
clean_map() {
  cat > "$MAP" <<'EOF'
{
  "paths":  { "/tmp/mono": "mono-canon", "/tmp/other": "other-canon" },
  "trackers": {
    "mono-canon": { "system": "board", "names": ["mono"], "github": "Org/mono-canon" },
    "alpha":      { "repo": "mono-canon", "path": "apps/alpha" },
    "labonly":    { "repo": "other-canon" },
    "default":    { "system": "board" }
  }
}
EOF
}

@test "GUARD: the doctor is executable and present" {
  # Every test below shells out to it by path. Without this, a rename turns the whole
  # file into 12 vacuous passes-by-absence.
  [ -x "$DOCTOR" ]
}

@test "a fully-resolving map passes" {
  clean_map
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'all checks passed'
}

@test "SKIP is not PASS: the lab check reports SKIP when the overlay is absent" {
  # A doctor that reports green because it could not look is the disease it exists to
  # catch. The sandbox has no lab-roots.sh, so this must say SKIP -- never PASS.
  clean_map
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'SKIP  lab-roots.sh unavailable'
  refute_output --partial 'PASS  all 0 lab projects'
}

@test "the clean map's code locations are checked, not skipped" {
  # NEGATIVE CONTROL for the failure below: on a clean map the check must run.
  clean_map
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'PASS  all 1 app paths have a repo'
}

@test "a path with no repo fails: the resolver never consults it" {
  clean_map
  jq '.trackers.labonly = { "path": "apps/lab" }' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.labonly has path "apps/lab" but no repo'
}

@test "a dangling repo relation fails, and names it" {
  # This is the relation the lab join rides on. A dangling one silently reads an empty
  # namespace rather than erroring.
  clean_map
  jq '.trackers.labonly.repo = "no-such-repo"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'repo "no-such-repo"'
}

@test "a board naming a project with no sheet fails and names it; one with a lab and a code passes" {
  clean_map
  jq '.trackers.labonly.board = "alpha"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.labonly has board "alpha", which names no project with a lab and a code'
  jq '.trackers.alpha.lab = "personal" | .trackers.alpha.code = "al"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  all 1 board relations name a sheet'
  refute_output --partial 'has board'
  # A board that is not a name fails by itself and does not abort the check for the ones after it.
  jq '.trackers = ({"aaa": {"board": ["x"]}} + .trackers) | .trackers["mono-canon"].board = "nope"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.aaa has board "["x"]"'
  assert_output --partial 'trackers.mono-canon has board "nope"'
}

@test "a tracker client that clients does not define fails and names it; a defined one passes" {
  # A typo'd client hides a work project on the work machine too (project_visible), so the
  # doctor is where it surfaces.
  clean_map
  jq '.clients = {"acme": {"profile": "acmework"}} | .trackers.alpha.client = "acme"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  all 1 tracker clients name a clients profile'
  refute_output --partial 'has client'
  jq '.trackers.labonly.client = "acmee"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.labonly has client "acmee", which clients does not define with a profile'
  refute_output --partial 'tracker clients name a clients profile'
}

@test "work projects this machine does not list still resolve: the registry is shared" {
  # On the personal box a work tracker is hidden from project_keys, but its repo relation and
  # its runtime keys are the registry's, true on every machine; only its own machine lists it.
  clean_map
  jq '.clients = {"acme": {"profile": "acmework"}}
    | .trackers.wapp = {"client": "acme", "repo": "wrepo", "lab": "acmework", "type": "app"}
    | .trackers.wrepo = {"client": "acme"}' \
    "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  mkdir -p "$AGENT_DIR/lessons" && : > "$AGENT_DIR/lessons/wrepo.md"
  # A notes stub: this machine lists $STUB_PROFILES and is $STUB_MACHINE.
  cat > "$SANDBOX/bin/notes" <<'SH'
#!/usr/bin/env bash
case "$*" in
  "config --profiles") printf '%s\n' $STUB_PROFILES ;;
  "config --machine-profile") echo "$STUB_MACHINE" ;;
esac
SH
  chmod +x "$SANDBOX/bin/notes"
  STUB_PROFILES=personal STUB_MACHINE=personal run "$DOCTOR" "$MAP"
  assert_success
  refute_output --partial 'names no registered project'
  refute_output --partial '"wrepo"'
  refute_output --partial 'is not a notes profile'
  # Its own machine checks its lab: there, a lab that is not a profile fails.
  jq '.trackers.wapp.lab = "acmewrk"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  STUB_PROFILES="personal acmework" STUB_MACHINE=acmework run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.wapp has lab "acmewrk"'
}

@test "a string comment key in trackers does not hide the relations after it" {
  # NEGATIVE CONTROL: an unguarded `.trackers | to_entries[] | .value.repo` dies on the
  # first string value, so every relation after it went unchecked and the check still
  # printed PASS for the ones before it.
  clean_map
  jq '.trackers = ({"_comment": "doc"} + .trackers) | .trackers.alpha.repo = "nope" | .trackers.labonly.repo = "nope"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.alpha has repo "nope"'
  assert_output --partial 'trackers.labonly has repo "nope"'
}

@test "row-id codes: a shared code fails and names both projects" {
  clean_map
  jq '.trackers.alpha.code = "mo" | .trackers.labonly.code = "mo"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial '"mo" is shared by alpha, labonly'
}

@test "row-id codes: a malformed code fails; distinct well-formed codes pass" {
  clean_map
  jq '.trackers.alpha.code = "al" | .trackers.labonly.code = "Lab-1"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.labonly has code "Lab-1"'
  jq '.trackers.labonly.code = "lab"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  all 2 row-id codes checked'
  refute_output --partial 'code "'
}

@test "releaseFrom: a project the release-cut lane cuts with no releaseFrom fails and names it (ar-11678)" {
  clean_map
  export RELEASE_CUT_CONF="$HOME/release-cut.json"
  printf '{"_doc": "d", "alpha": {"cut_workflow": "cut-alpha.yml"}}' > "$RELEASE_CUT_CONF"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.alpha has no releaseFrom, yet cut-alpha.yml cuts it'
  # Negative control: with the line's start set, the check passes and names nothing.
  jq '.trackers.alpha.releaseFrom = "v1.0.0"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  every project the release-cut lane cuts has a releaseFrom'
  refute_output --partial 'has no releaseFrom'
  # A cut project with no tracker at all fails too, never passes for want of a field to read.
  printf '{"ghost": {"cut_workflow": "cut-ghost.yml"}}' > "$RELEASE_CUT_CONF"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.ghost has no releaseFrom, yet cut-ghost.yml cuts it'
}

@test "releaseFrom: no release-cut registry is a SKIP and a broken one a FAIL, never a PASS" {
  clean_map
  export RELEASE_CUT_CONF="$HOME/no-such.json"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'SKIP  no release-cut registry at'
  refute_output --partial 'every project the release-cut lane cuts'
  # A registry that does not parse fails, never reads as a registry with nothing to check.
  printf '{"alpha": {' > "$HOME/no-such.json"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'is not a JSON object'
  refute_output --partial 'PASS  every project the release-cut lane cuts'
}

@test "a names that is not a list of names, or a slug that is not owner/repo, fails" {
  clean_map
  jq '.trackers["mono-canon"].names = "mono" | .trackers.alpha.forgejo = "alpha"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.mono-canon.names is not a list of non-empty strings'
  assert_output --partial 'trackers.alpha slug "alpha" is not owner/repo'
}

@test "a spelling two projects claim fails and names both; the clean map has none" {
  # The index order decides which wins and the loser silently loses its rows, so it is banned
  # outright rather than left to the lookup.
  clean_map
  run "$DOCTOR" "$MAP"
  assert_output --partial 'spellings in the name index name one project'
  refute_output --partial 'names more than one project'
  jq '.trackers.alpha.names = ["mono"]' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'spelling "mono" names more than one project: alpha'
  assert_output --partial 'mono-canon'
}

@test "every spelling the queue, runs.jsonl and outcomes wrote resolves, or the doctor names it" {
  clean_map
  mkdir -p "$AGENT_DIR/queue/queued" "$AGENT_DIR/outcomes/mono-canon" "$XDG_STATE_HOME/ci"
  printf -- '---\nproject: mono\n---\nproject: not-this-line\n' > "$AGENT_DIR/queue/queued/a.md"
  printf '%s\n' '{"repo":"Org/mono-canon"}' '{"repo":"other"}' > "$XDG_STATE_HOME/ci/runs.jsonl"
  printf '%s\n' '{"prs":[{"repo":"Org/alpha"}]}' > "$AGENT_DIR/outcomes/mono-canon/2026-11.jsonl"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  all 4 spellings in the queue, runs.jsonl and outcomes resolve'
  printf -- '---\nproject: mono-old\n---\n' > "$AGENT_DIR/queue/queued/b.md"
  printf '%s\n' '{"repo":"mono-old"}' >> "$XDG_STATE_HOME/ci/runs.jsonl"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial '"mono-old" (2 in queue,runs.jsonl) names no project'
  refute_output --partial '"not-this-line"'
  jq '.trackers["mono-canon"].names += ["mono-old"]' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  all 5 spellings in the queue, runs.jsonl and outcomes resolve'
}

@test "an ~/.agent key under an unregistered name fails, and names it with its kinds" {
  # A lesson no preflight injects, a board no daemon polls: filed where nothing reads.
  clean_map
  mkdir -p "$AGENT_DIR/plans/ghost-project" "$AGENT_DIR/sessions/ghost-project"
  printf 'x\n' > "$AGENT_DIR/lessons/ghost-project.md"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial "runtime key \"ghost-project\" (lessons plans sessions) under $AGENT_DIR"
}

@test "an ~/.agent key that is another spelling of a project names the key its files belong under" {
  clean_map
  mkdir -p "$AGENT_DIR/plans/mono"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial "runtime key \"mono\" (plans) under $AGENT_DIR is another spelling of mono-canon; readers look under mono-canon"
}

@test "registered keys, an anchor's decisions log and reserved _ keys pass" {
  clean_map
  mkdir -p "$AGENT_DIR/plans/alpha" "$AGENT_DIR/sessions/_unscoped" "$AGENT_DIR/anchors"
  printf 'x\n' > "$AGENT_DIR/lessons/mono-canon.md"
  printf 'x\n' > "$AGENT_DIR/anchors/alpha.decisions.md"
  printf 'x\n' > "$AGENT_DIR/anchors/README.md"
  printf 'x\n' > "$AGENT_DIR/sessions/index.tsv"
  anchors_for mono-canon other-canon alpha   # an anchors dir is checked for completeness too
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial "PASS  all 3 runtime keys under $AGENT_DIR are registered projects"
}

@test "a worktree-named key fails: worktree names are never keys" {
  clean_map
  mkdir -p "$AGENT_DIR/sessions/mono-agent-3"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial '"mono-agent-3" (sessions)'
}

@test "invalid JSON fails instead of silently reading as empty" {
  printf '{ "paths": { oops\n' > "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'not valid JSON'
}

@test "a missing map fails rather than passing vacuously" {
  run "$DOCTOR" "$HOME/definitely-not-here.json"
  assert_failure
  assert_output --partial 'no project map at'
}

@test "the tracker fallback 'default' is not treated as a project" {
  # Otherwise every typo would resolve to it and the whole doctor would be a no-op.
  clean_map
  mkdir -p "$AGENT_DIR/queue/queued"
  printf -- '---\nproject: default\n---\n' > "$AGENT_DIR/queue/queued/a.md"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial '"default" (1 in queue) names no project'
}

# -- lab and type: the schema, and lab dirs match the registry both ways --
# The registry owns each project's wiring now; a summary.md marker used to, and nothing
# checked it. The notes stub answers `config --profiles` from the fixture and
# `--profile P path projects` from path.<P>.projects.

lab_root() { # $1=profile -> a projects/current root the stub reports for it
  local r="$HOME/vault/$1/projects/current"
  mkdir -p "$r"
  printf '%s\n' "$r" > "$NOTES_FIXTURE/path.$1.projects"
  printf '%s' "$r"
}

lab_map() {
  cat > "$MAP" <<'EOF'
{
  "paths":  { "/tmp/mono": "mono-canon" },
  "trackers": {
    "mono-canon": { "system": "board" },
    "alpha":      { "repo": "mono-canon", "lab": "personal", "type": "app" },
    "default":    { "system": "board" }
  }
}
EOF
}

@test "a lab entry whose dir sits under its profile passes" {
  lab_map
  mkdir -p "$(lab_root personal)/alpha"
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'lab dirs match the registry both ways'
}

@test "a type outside game|app|infra fails, and names it" {
  lab_map
  mkdir -p "$(lab_root personal)/alpha"
  jq '.trackers.alpha.type = "website"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.alpha has type "website"'
}

@test "a lab with no type fails" {
  lab_map
  mkdir -p "$(lab_root personal)/alpha"
  jq 'del(.trackers.alpha.type)' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'has lab "personal" but no type'
}

@test "a lab that is not a notes profile fails" {
  lab_map
  jq '.trackers.alpha.lab = "nowhere"' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'lab "nowhere", which is not a notes profile'
}

@test "a lab entry with no dir under its profile fails" {
  lab_map
  lab_root personal >/dev/null
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'has no alpha/'
}

@test "an archived dir satisfies the registry entry" {
  lab_map
  local r; r="$(lab_root personal)"
  mkdir -p "$(dirname "$r")/archived/alpha"
  run "$DOCTOR" "$MAP"
  assert_success
}

@test "a dir under the WRONG profile fails from both sides" {
  # The move-between-orgs case: the dir went to work, the registry still says personal.
  lab_map
  lab_root personal >/dev/null
  mkdir -p "$(lab_root work)/alpha"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'sits under profile work but trackers.alpha.lab is "personal"'
  assert_output --partial 'has no alpha/'
}

@test "a dir under a profile with no lab in the registry fails" {
  lab_map
  mkdir -p "$(lab_root personal)/alpha" "$(lab_root personal)/stray"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'lab project "stray" sits under profile personal but trackers.stray.lab is "unset"'
}

@test "without the notes CLI the dir match is a SKIP, never a silent pass" {
  lab_map
  rm -f "$SANDBOX/bin/notes"
  PATH="$SANDBOX/bin:/usr/bin:/bin" run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'SKIP  notes CLI unavailable'
}

# ── 5b. every project has an anchor, inside its budget ──────────────────────

# anchors_for <name>... -- a small anchor for each, so only the one a test breaks fails.
anchors_for() {
  mkdir -p "$AGENT_DIR/anchors"
  local n
  for n in "$@"; do printf '# %s\n\n## Key URLs & facts\n- a fact\n' "$n" > "$AGENT_DIR/anchors/$n.md"; done
}

@test "anchors: no anchors dir is a SKIP, never a PASS" {
  clean_map
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial "SKIP  no $AGENT_DIR/anchors"
}

@test "anchors: every project with an anchor passes; a repo-only key needs none" {
  # labonly has a repo and no path: no directory resolves to it, so no session reads an
  # anchor for it. NEGATIVE CONTROL for the failures below.
  clean_map
  anchors_for mono-canon other-canon alpha
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'PASS  all 3 projects have an anchor inside the budget'
}

@test "anchors: a project with no anchor fails and names it" {
  clean_map
  anchors_for mono-canon other-canon
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'FAIL  project "alpha" has no anchor'
}

@test "anchors: an anchor past the injected budget fails" {
  clean_map
  anchors_for mono-canon other-canon alpha
  { echo "## Blockers / known issues"; head -c 7000 /dev/zero | tr '\0' 'x'; echo; } \
    >> "$AGENT_DIR/anchors/alpha.md"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'FAIL  anchor alpha injects'
}

@test "anchors: a long decisions log is not counted, since it is not injected" {
  clean_map
  anchors_for mono-canon other-canon alpha
  { echo "## Decisions log"; head -c 9000 /dev/zero | tr '\0' 'x'; echo; echo "## Links"; } \
    >> "$AGENT_DIR/anchors/alpha.md"
  run "$DOCTOR" "$MAP"
  assert_success
}

@test "anchors: key facts past their own budget fail" {
  clean_map
  anchors_for mono-canon other-canon alpha
  { head -c 2500 /dev/zero | tr '\0' 'x'; echo; } >> "$AGENT_DIR/anchors/alpha.md"
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'FAIL  anchor alpha has'
  assert_output --partial 'bytes of key facts'
}

# -- 6d. a game project's lab stage agrees with its game's status --
# A real git repo whose origin/main holds the game JSON, so the doctor reads the same ref
# production does; the checkout is left on a different status to prove it is not read.

staged_game() { # $1=lab stage $2=game status on origin/main ("" for no Game JSON)
  local repo="$HOME/games" r
  cat > "$MAP" <<'JSON'
{
  "trackers": {
    "games-canon": { "system": "board" },
    "shooter":     { "repo": "games-canon", "path": "Assets/Games/Shooter", "lab": "personal", "type": "game" },
    "default":     { "system": "board" }
  }
}
JSON
  jq --arg r "$repo" '.paths = {($r): "games-canon"}' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  mkdir -p "$repo/Assets/Games/Shooter/Resources/Games"
  git init -q "$repo"
  [ -z "$2" ] || printf '{"category":"Game","status":"%s"}\n' "$2" > "$repo/Assets/Games/Shooter/Resources/Games/shooter.json"
  git -C "$repo" add -A
  git -C "$repo" -c user.email=t@e -c user.name=t commit -q --allow-empty -m init
  git -C "$repo" update-ref refs/remotes/origin/main HEAD
  [ -z "$2" ] || printf '{"category":"Game","status":"Draft"}\n' > "$repo/Assets/Games/Shooter/Resources/Games/shooter.json"
  r="$(lab_root personal)/shooter"
  mkdir -p "$r"
  printf '# shooter\nVersion: v0.1.0 #%s\n\n## Inbox\n' "$1" > "$r/summary.md"
  printf 'draft dev alpha beta prod\n' > "$NOTES_FIXTURE/stages"
  printf 'lab_roots() { printf "%%s\\n" "%s"; }\n' "$HOME/vault/personal/projects/current" > "$HOME/lab-roots.sh"
  export LAB_ROOTS_LIB="$HOME/lab-roots.sh" LAB_CURRENT="$HOME/vault/personal/projects/current" LAB_FEED_LIB="$REPO_ROOT/.local/lib/lab-feed.sh"
}

@test "game stage: a lab tag equal to the game status on origin/main passes" {
  staged_game alpha Alpha
  run "$DOCTOR" "$MAP"
  assert_output --partial 'PASS  1 game project(s): lab stage agrees with the game status'
}

@test "game stage: a lab tag that differs from the game status fails, and names both fixes" {
  staged_game beta Dev
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'game project "shooter" is #beta on its lab sheet but its game status is dev on origin/main'
  assert_output --partial 'notes projects --stage shooter --set dev'
}

@test "game stage: a game path with no Game JSON warns that it cannot be checked" {
  staged_game dev ''
  run "$DOCTOR" "$MAP"
  assert_output --partial 'game project "shooter" has no Game-category JSON under Assets/Games/Shooter on origin/main'
}

# -- 7b. a shipping app's sheet is ahead of its newest release tag --
# A real git repo with a product tag, so the doctor runs the same tag ladder production does.

tagged_app() { # $1=sheet Version line ("" for none) $2=tag (none when empty)
  lab_map
  local repo="$HOME/mono" r
  git init -q "$repo"
  # Dated before RELEASE_NOTES_SINCE, so these tags are history that needs no note.
  GIT_COMMITTER_DATE=2026-01-01T00:00:00 git -C "$repo" -c user.email=t@e -c user.name=t commit -q --allow-empty -m init
  [ -z "$2" ] || git -C "$repo" tag "alpha-$2"
  jq --arg r "$repo" '.paths = {($r): "mono-canon"}' "$MAP" > "$MAP.t" && mv "$MAP.t" "$MAP"
  r="$(lab_root personal)/alpha"
  mkdir -p "$r"
  { printf '# alpha\n'; [ -z "$1" ] || printf 'Version: %s #prod\n' "$1"; printf '\n## Inbox\n\n## Tasks\n'; } > "$r/README.md"
  export GIT_RELEASE_LIB="$REPO_ROOT/.local/lib/git-release.sh"
}

@test "release: a sheet one patch past its tag passes" {
  tagged_app v1.2.1 v1.2.0
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'all 1 shipping apps and games have a sheet ahead of their newest tag'
}

@test "release: a sheet at its tag warns, the roll is due on the next pass" {
  tagged_app v1.2.0 v1.2.0
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'WARN  lab project "alpha" sheet v1.2.0 is the shipped tag'
}

@test "release: a sheet behind its tag fails, and names the roll" {
  tagged_app v1.1.9 v1.2.0
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'sheet v1.1.9 is behind its shipped tag v1.2.0 (run: agentctl-wave-roll alpha)'
}

@test "release: version order is semver, not string order" {
  tagged_app v1.10.0 v1.9.3
  run "$DOCTOR" "$MAP"
  assert_success
  refute_output --partial 'behind its shipped tag'
}

tag_since() { # $1=tag version, on a newer commit
  GIT_COMMITTER_DATE=2026-11-12T00:00:00 git -C "$HOME/mono" -c user.email=t@e -c user.name=t commit -q --allow-empty -m "$1"
  git -C "$HOME/mono" tag "alpha-$1"
}

@test "release: the newest tag is the one compared, and the one the sheet sits on is the roll's WARN" {
  tagged_app v1.2.1 v1.2.0
  tag_since v1.2.1
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'sheet v1.2.1 is the shipped tag'
}

@test "release: a sheet behind its tags is one finding, not one per tag" {
  tagged_app v1.2.0 v1.1.0
  tag_since v1.2.0
  tag_since v1.2.1
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'sheet v1.2.0 is behind its shipped tag v1.2.1'
  assert_equal "$(grep -c 'behind its shipped tag' <<<"$output")" 1
}

@test "release: a shipping app with no Version line fails" {
  tagged_app "" v1.2.0
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'ships v1.2.0 but its sheet declares no Version: line'
}

@test "release: an app with no tag is not compared, and says SKIP" {
  tagged_app v0.0.1 ""
  run "$DOCTOR" "$MAP"
  assert_success
  assert_output --partial 'SKIP  no app or game here has a sheet and a release tag to compare'
}

@test "a repo whose games declare buildTags must declare its own tagGlob, one owner per tag" {
  cat > "$MAP" <<'EOF'
{
  "paths":    { "/tmp/mono": "mono-canon" },
  "trackers": {
    "mono-canon": { "system": "board" },
    "game":       { "repo": "mono-canon", "buildTags": ["v*-game*"] }
  }
}
EOF
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.mono-canon has no tagGlob'
  # Negative control: the same map with the repo's family declared passes that check.
  sed -i 's/"mono-canon": { "system": "board" }/"mono-canon": { "system": "board", "tagGlob": "v*" }/' "$MAP"
  run "$DOCTOR" "$MAP"
  refute_output --partial 'has no tagGlob'
}

@test "testWorkflows is a list of .github/workflows paths on a tracker with a github slug" {
  cat > "$MAP" <<'EOF2'
{
  "paths":    { "/tmp/r": "r" },
  "trackers": {
    "r":    { "system": "board", "github": "Org/r", "testWorkflows": ["tests.yml"] },
    "bare": { "system": "board", "testWorkflows": [".github/workflows/tests.yml"] }
  }
}
EOF2
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.r.testWorkflows has "tests.yml"'
  assert_output --partial 'trackers.bare.testWorkflows needs a github slug'
  # Negative control: a declared path on a tracker with its slug passes the check.
  sed -i 's|\["tests.yml"\]|[".github/workflows/tests.yml"]|; s|"bare": { "system": "board", |"bare": { "system": "board", "github": "Org/bare", |' "$MAP"
  run "$DOCTOR" "$MAP"
  refute_output --partial 'testWorkflows'
}

@test "buildWorkflows and artifactStore are checked like testWorkflows: paths in the repo, on a tracker with a github slug" {
  cat > "$MAP" <<'EOF2'
{
  "paths":    { "/tmp/r": "r" },
  "trackers": {
    "r":    { "system": "board", "github": "Org/r", "buildWorkflows": ["release.yml"], "artifactStore": "../art.py" },
    "bare": { "system": "board", "buildWorkflows": [".github/workflows/release.yml"], "artifactStore": "art.py" }
  }
}
EOF2
  run "$DOCTOR" "$MAP"
  assert_failure
  assert_output --partial 'trackers.r.buildWorkflows has "release.yml"'
  assert_output --partial 'trackers.bare.buildWorkflows needs a github slug'
  assert_output --partial 'trackers.r.artifactStore is "../art.py"'
  assert_output --partial 'trackers.bare.artifactStore needs a github slug'
  # Negative control: the same declarations done right pass every one of these checks.
  sed -i 's|\["release.yml"\]|[".github/workflows/release.yml"]|; s|"\.\./art.py"|".github/actions/artifact/artifact.py"|; s|"bare": { "system": "board", |"bare": { "system": "board", "github": "Org/bare", |' "$MAP"
  run "$DOCTOR" "$MAP"
  refute_output --partial 'buildWorkflows'
  refute_output --partial 'artifactStore'
}

# gatus_map: one app with a prod k8s target, and one game whose prod server is on k8s too: a
# game server is UDP and sleeps until played, so it needs no HTTP check.
gatus_map() {
  cat > "$MAP" <<'JSON'
{
  "channels": { "prod": "beta" },
  "trackers": {
    "shop": { "type": "app", "targets": [ { "id": "shop-prod", "channel": "prod", "pinned": { "tag": true },
      "live": { "k8s": { "context": "c", "namespace": "n", "deployment": "d" } } } ] },
    "game": { "type": "game", "targets": [ { "id": "game-server", "channel": "prod", "pinned": { "tag": true },
      "live": { "k8s": { "context": "c", "namespace": "g", "deployment": "d" } } } ] }
  }
}
JSON
  mkdir -p "$HOME/gatus/api/v1/endpoints"
  # The sandbox home has a space, which a URL spells %20; a file URL drops the query.
  export CC_GATUS_URL="file://${HOME// /%20}/gatus"
}

@test "gatus: an app with a prod web target and no Gatus group warns and names it; a game needs none" {
  gatus_map
  echo '[{"group":"other","name":"x"}]' > "$HOME/gatus/api/v1/endpoints/statuses"
  run "$DOCTOR" "$MAP"
  assert_output --partial 'WARN  app "shop" has a prod web target but no Gatus check in group "shop"'
  refute_output --partial '"game"'
}

@test "gatus: an app whose group reports passes" {
  gatus_map
  echo '[{"group":"shop","name":"web"}]' > "$HOME/gatus/api/v1/endpoints/statuses"
  run "$DOCTOR" "$MAP"
  assert_output --partial "PASS  every app with a prod web target has a Gatus group (1 apps)"
}

@test "gatus: an unreachable Gatus is a SKIP, never a PASS" {
  gatus_map
  run "$DOCTOR" "$MAP"
  assert_output --partial "SKIP  Gatus at $CC_GATUS_URL did not answer"
  refute_output --partial "Gatus group ("
}

# 7c: the exporter's forgejo_repos is a copy of the map's Forgejo slugs (home-config FORGEJO_REPOS).
# NEGATIVE CONTROL: before it, a slug the feed lacked surfaced only as session-outcomes' nightly
# STALLED (tilecast, 2026-11-18).
fj_feed() {
  export SCHEDULES_RUNS_LEDGER="$HOME/ci/runs.jsonl"
  mkdir -p "$HOME/ci"
  jq -n --argjson r "$1" '{exporter: {forgejo_repos: $r}}' > "$HOME/ci/sync.json"
  write_map <<'JSON'
{ "trackers": { "infra": { "forgejo": "o/Infra" }, "game": { "forgejo": "o/game" }, "web": { "github": "o/web" } } }
JSON
}

@test "forgejo feed: a map slug the exporter feed lacks fails and names it; a listed one passes" {
  fj_feed '["o/infra"]'
  run "$DOCTOR" "$MAP"
  assert_output --partial "FAIL  the map lists Forgejo repo o/game but the exporter feed's forgejo_repos lacks it"
  refute_output --partial "Forgejo repo o/infra"
  fj_feed '["o/infra", "o/game"]'
  run "$DOCTOR" "$MAP"
  assert_output --partial "PASS  the exporter feed lists all 2 Forgejo repos the map names"
}

@test "forgejo feed: no synced feed is a SKIP, never a PASS" {
  fj_feed '[]'
  rm "$HOME/ci/sync.json"
  run "$DOCTOR" "$MAP"
  assert_output --partial "SKIP  no exporter feed with forgejo_repos"
  refute_output --partial "Forgejo repos the map names"
}
