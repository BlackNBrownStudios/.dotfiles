#!/usr/bin/env bats
# project-map add: the one way a project enters the registry.
#
# notes and `project-map doctor` (the add's own child process) are stubbed; every call lands in calls.log. The anchor
# regen runs in process (`sessions anchor`), so a test asserts the anchor it scaffolds.
# The registry is a symlink, as stow makes it, so a write that replaced the link would show.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  PM="$REPO_ROOT/.local/bin/project-map"
  LOG="$SANDBOX/calls.log"
  export LOG
  : > "$LOG"

  REPO="$SANDBOX/repos/mono"
  mkdir -p "$REPO/apps/alpha" "$SANDBOX/repos/solo/sub" "$SANDBOX/private"
  git -C "$REPO" init -q -b main
  git -C "$SANDBOX/repos/solo" init -q -b main

  REAL_MAP="$SANDBOX/private/project-map.json"
  cat > "$REAL_MAP" <<EOF
{
  "paths": { "$REPO": "mono", "/elsewhere/tools": "tools" },
  "trackers": {
    "_comment": "a string value",
    "mono": { "system": "none", "names": ["monorepo"] },
    "taken": { "repo": "mono", "lab": "alpha", "type": "app" }
  }
}
EOF
  MAP="$HOME/project-map.json"
  ln -s "$REAL_MAP" "$MAP"
  export PROJECT_MAP_FILE="$MAP"

  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
if [ "$1 $2" = "projects --stages" ]; then echo "draft dev alpha beta prod"; exit 0; fi
# The anchor regen reads the new project's page; none here, so its Lab section says so.
if [ "$1 $3" = "projects --json" ]; then exit 1; fi
echo "notes $*" >> "$LOG"
if [ "$1 $2" = "config --profiles" ]; then printf 'alpha\nbeta\n'; exit 0; fi
exit "${NOTES_NEW_RC:-0}"
EOF
  cat > "$SANDBOX/bin/project-map" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "doctor $PROJECT_MAP_FILE" ] || { echo "unexpected: project-map $*" >&2; exit 64; }
echo "doctor" >> "$LOG"
exit "${DOCTOR_RC:-0}"
EOF
  cat > "$SANDBOX/bin/project-stage-check" <<'EOF'
#!/usr/bin/env bash
echo "stage-check $*" >> "$LOG"
[ "$2" = "--stage" ] || { echo "declares no stage; pass --stage"; exit 2; }
echo "FAIL a brief"
exit "${STAGE_RC:-0}"
EOF
  chmod +x "$SANDBOX/bin/notes" "$SANDBOX/bin/project-map" "$SANDBOX/bin/project-stage-check"
}

entry() { jq -c --arg n "$1" '.trackers[$n]' "$REAL_MAP"; }

# refused <args...> -- the add fails and the registry is byte-identical.
refused() {
  cp "$REAL_MAP" "$SANDBOX/before.json"
  run "$PM" add "$@"
  assert_failure
  REFUSED_OUT="$output"
  cmp -s "$REAL_MAP" "$SANDBOX/before.json"
  [ -L "$MAP" ]
  run grep -c 'projects --new' "$LOG"
  assert_output 0
}

@test "an app inside a repo: entry written, lab scaffolded, anchor scaffolded, doctor run, in order" {
  run "$PM" add beta-app --type app --lab beta --repo mono --path apps/alpha/ --branch develop
  assert_success
  assert_equal "$(entry beta-app)" '{"repo":"mono","path":"apps/alpha","branch":"develop","lab":"beta","type":"app"}'
  [ -L "$MAP" ]
  run grep -v 'config --profiles' "$LOG"
  assert_output "notes --profile beta projects --new beta-app
doctor"
  [ -f "$HOME/.agent/anchors/beta-app.md" ]
}

@test "a whole repo: --repo-dir registers the checkout under paths with the name" {
  run "$PM" add solo --type infra --repo-dir "$SANDBOX/repos/solo"
  assert_success
  assert_equal "$(jq -r --arg p "$SANDBOX/repos/solo" '.paths[$p]' "$REAL_MAP")" solo
  assert_equal "$(entry solo)" '{"type":"infra"}'
  run grep -c 'projects --new' "$LOG"
  assert_output 0
}

@test "a repo key paths already holds gains its type and lab" {
  run "$PM" add tools --type app --lab alpha
  assert_success
  assert_equal "$(entry tools)" '{"lab":"alpha","type":"app"}'
}

@test "a failed scaffold puts the registry back byte for byte" {
  cp "$REAL_MAP" "$SANDBOX/before.json"
  NOTES_NEW_RC=1 run "$PM" add gamma --type game --lab alpha --repo mono
  assert_failure
  assert_output --partial "back as it was"
  cmp "$REAL_MAP" "$SANDBOX/before.json"
  [ -L "$MAP" ]
}

@test "a failing doctor fails the command but keeps the entry" {
  DOCTOR_RC=1 run "$PM" add delta --type infra
  assert_failure
  assert_equal "$(entry delta)" '{"type":"infra"}'
}

@test "an add splices the entry in: compact rows survive, nothing else reflows" {
  cp "$REAL_MAP" "$SANDBOX/before.json"
  run "$PM" add solo --type infra --repo-dir "$SANDBOX/repos/solo"
  assert_success
  [ -L "$MAP" ]
  run diff "$SANDBOX/before.json" "$REAL_MAP"
  assert_output "2c2
<   \"paths\": { \"$REPO\": \"mono\", \"/elsewhere/tools\": \"tools\" },
---
>   \"paths\": { \"$REPO\": \"mono\", \"/elsewhere/tools\": \"tools\", \"$SANDBOX/repos/solo\": \"solo\" },
6c6,9
<     \"taken\": { \"repo\": \"mono\", \"lab\": \"alpha\", \"type\": \"app\" }
---
>     \"taken\": { \"repo\": \"mono\", \"lab\": \"alpha\", \"type\": \"app\" },
>     \"solo\": {
>       \"type\": \"infra\"
>     }"
}

@test "a registry with no trackers object gains one, in the file's indent" {
  printf '{\n  "paths": {}\n}\n' > "$REAL_MAP"
  run "$PM" add epsilon --type app
  assert_success
  assert_equal "$(cat "$REAL_MAP")" '{
  "paths": {},
  "trackers": {
    "epsilon": {
      "type": "app"
    }
  }
}'
}

@test "empty paths and trackers objects open up in the file's indent" {
  printf '{\n  "paths": {},\n  "trackers": {   }\n}\n' > "$REAL_MAP"
  run "$PM" add solo --type app --repo-dir "$SANDBOX/repos/solo"
  assert_success
  assert_equal "$(cat "$REAL_MAP")" "{
  \"paths\": {
    \"$SANDBOX/repos/solo\": \"solo\"
  },
  \"trackers\": {
    \"solo\": {
      \"type\": \"app\"
    }
  }
}"
}

@test "CRLF line endings survive an add" {
  printf '{\r\n  "trackers": {\r\n    "m": { "x": 1 }\r\n  }\r\n}\r\n' > "$REAL_MAP"
  run "$PM" add epsilon --type app
  assert_success
  assert_equal "$(grep -c $'\r$' "$REAL_MAP")" "$(wc -l < "$REAL_MAP")"
  assert_equal "$(wc -l < "$REAL_MAP")" 8
}

@test "a layout the splice cannot read leaves the registry unchanged" {
  printf '{"paths": null, "trackers": {}}\n' > "$REAL_MAP"
  refused solo --type app --repo-dir "$SANDBOX/repos/solo"
}

@test "refused: a name already in trackers" { refused taken --type app; }
@test "refused: a repo key that already has a tracker entry" { refused mono --type app; }
@test "refused: another spelling of a project" { refused monorepo --type app; }
@test "refused: a bad name" { refused Bad.Name --type app; }
@test "refused: no type" { refused epsilon; }
@test "refused: a type outside the set" { refused epsilon --type client; }
@test "refused: --path without --repo" { refused epsilon --type app --path apps/alpha; }
@test "refused: --repo that is not a registry key" { refused epsilon --type app --repo nope; }
@test "refused: --path that is not a directory in the repo" { refused epsilon --type app --repo mono --path apps/zeta; }
@test "refused: --path escaping the repo" { refused epsilon --type app --repo mono --path ../x; }
@test "refused: --lab that is not a notes profile" { refused epsilon --type app --lab gamma; }
@test "refused: --repo and --repo-dir together" { refused epsilon --type app --repo mono --repo-dir "$SANDBOX/repos/solo"; }
@test "refused: --repo-dir below a checkout root" { refused epsilon --type app --repo-dir "$SANDBOX/repos/solo/sub"; }
@test "refused: --repo-dir already registered" { refused epsilon --type app --repo-dir "$REPO"; }
@test "refused: a repo key cannot also be part of another repo" { refused tools --type app --repo mono; }

assert_refusal_contains() { [[ "$REFUSED_OUT" == *"$1"* ]] || { echo "refusal said: $REFUSED_OUT" >&2; return 1; }; }

# --scaffold: the type's template cuts the code first, then the entry is written.
# scaffold_conf <json> -- the template file project-map reads (PROJECT_MAP_SCAFFOLD).
scaffold_conf() {
  printf '%s\n' "$1" > "$SANDBOX/scaffold.json"
  export PROJECT_MAP_SCAFFOLD="$SANDBOX/scaffold.json"
}

# a generator that makes apps/<slug>/mobile under the cwd, or fails when GEN_RC is set
make_generator() {
  cat > "$SANDBOX/bin/gen" <<'EOF'
#!/usr/bin/env bash
echo "gen $* in $PWD" >> "$LOG"
mkdir -p "apps/$1/mobile"
exit "${GEN_RC:-0}"
EOF
  chmod +x "$SANDBOX/bin/gen"
}

@test "scaffold, run template: the generator runs in the repo, then the entry, lab, anchor, doctor" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "branch": "main", "run": ["gen", "{name}"]}}'
  run "$PM" add zeta --type app --lab beta --scaffold
  assert_success
  [ -d "$REPO/apps/zeta/mobile" ]
  assert_equal "$(entry zeta)" '{"repo":"mono","path":"apps/zeta","branch":"main","lab":"beta","type":"app"}'
  run grep -v 'config --profiles' "$LOG"
  assert_output "gen zeta in $REPO
notes --profile beta projects --new zeta
doctor
stage-check zeta --stage draft"
  [ -f "$HOME/.agent/anchors/zeta.md" ]
}

@test "scaffold: a blocking stage gap is named, not an error; the entry stays" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  STAGE_RC=1 run "$PM" add zeta --type app --scaffold
  assert_success
  assert_output --partial "FAIL a brief"
  assert_output --partial "found a gap or an error for zeta (rows above); fix it before its first commit"
  [ -n "$(entry zeta)" ]
}

@test "scaffold: a stage check that cannot run fails the add and the entry stays" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  STAGE_RC=2 run "$PM" add zeta --type app --scaffold
  assert_failure
  assert_output --partial "project-stage-check could not run for zeta (exit 2; the entry stays)"
  [ -d "$REPO/apps/zeta" ]
  [ -n "$(entry zeta)" ]
}

@test "scaffold: a missing stage check fails the add, the entry stays" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  STAGE_CHECK=no-such-stage-check run "$PM" add zeta --type app --scaffold
  assert_failure
  assert_output --partial "no-such-stage-check not found; zeta was not stage-checked (the entry stays)"
  [ -n "$(entry zeta)" ]
}

@test "scaffold, run template: a failing generator leaves no folder and the registry alone" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  GEN_RC=3 refused zeta --type app --scaffold
  [ ! -e "$REPO/apps/zeta" ]
}

@test "scaffold, run template: a failed lab scaffold removes what the generator cut" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  cp "$REAL_MAP" "$SANDBOX/before.json"
  NOTES_NEW_RC=1 run "$PM" add zeta --type app --lab alpha --scaffold
  assert_failure
  [ ! -e "$REPO/apps/zeta" ]
  cmp "$REAL_MAP" "$SANDBOX/before.json"
}

@test "scaffold, git template: cloned with history dropped, registered under paths" {
  src="$SANDBOX/template-src"
  git init -q -b main "$src"
  echo hello > "$src/README.md"
  git -C "$src" -c user.name=t -c user.email=t@t add .
  git -C "$src" -c user.name=t -c user.email=t@t commit -q -m seed
  scaffold_conf "{\"infra\": {\"git\": \"$src\", \"dest\": \"$SANDBOX/repos\"}}"
  run "$PM" add omega --type infra --scaffold
  assert_success
  dest="$SANDBOX/repos/omega"
  [ -f "$dest/README.md" ]
  assert_equal "$(git -C "$dest" rev-parse --show-toplevel)" "$(realpath "$dest")"
  run git -C "$dest" rev-list --all
  assert_output ""
  assert_equal "$(jq -r --arg p "$(realpath "$dest")" '.paths[$p]' "$REAL_MAP")" omega
  assert_equal "$(entry omega)" '{"type":"infra"}'
}

@test "scaffold, git template: --repo-dir picks the destination; a bad source leaves nothing" {
  scaffold_conf "{\"infra\": {\"git\": \"$SANDBOX/no-such-source\"}}"
  refused omega --type infra --scaffold --repo-dir "$SANDBOX/repos/omega"
  [ ! -e "$SANDBOX/repos/omega" ]
}

@test "refused: --scaffold for a type with no template" {
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  refused omega --type game --scaffold
  assert_refusal_contains 'no template for type "game"'
}

@test "refused: --scaffold with no template file" {
  export PROJECT_MAP_SCAFFOLD="$SANDBOX/absent.json"
  refused omega --type app --scaffold
  assert_refusal_contains 'no template file'
}

@test "refused: --scaffold into a folder that exists" {
  make_generator
  mkdir -p "$REPO/apps/zeta"
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  refused zeta --type app --scaffold
  assert_refusal_contains 'already exists'
}

@test "refused: --scaffold with --repo, which the template sets" {
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  refused zeta --type app --scaffold --repo mono
  assert_refusal_contains 'sets the repo and path'
}

@test "refused: --scaffold on a key paths already holds" {
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  refused tools --type app --scaffold
  assert_refusal_contains 'already a key in paths'
}

@test "refused: a git template with no dest and no --repo-dir" {
  scaffold_conf '{"infra": {"git": "/x"}}'
  refused omega --type infra --scaffold
  assert_refusal_contains 'names no dest'
}

@test "refused: a run template on a checkout with uncommitted changes" {
  make_generator
  echo wip > "$REPO/wip.txt"
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  refused zeta --type app --scaffold
  assert_refusal_contains 'uncommitted changes'
  [ ! -e "$REPO/apps/zeta" ]
}

@test "refused: a run template whose branch is not the checked-out one" {
  make_generator
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "branch": "develop", "run": ["gen", "{name}"]}}'
  refused zeta --type app --scaffold
  assert_refusal_contains 'is not on develop'
}

@test "scaffold, run template: files the generator changed outside its folder are named, not reset" {
  cat > "$SANDBOX/bin/gen" <<'EOF'
#!/usr/bin/env bash
mkdir -p "apps/$1"
echo locked > lockfile.txt
EOF
  chmod +x "$SANDBOX/bin/gen"
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  NOTES_NEW_RC=1 run "$PM" add zeta --type app --lab alpha --scaffold
  assert_failure
  assert_output --partial "review git -C $REPO status"
  [ ! -e "$REPO/apps/zeta" ]
  [ -f "$REPO/lockfile.txt" ]
}

@test "scaffold: an interrupt after the cut removes it" {
  cat > "$SANDBOX/bin/gen" <<'EOF'
#!/usr/bin/env bash
mkdir -p "apps/$1"
kill -TERM "$PPID"
sleep 5
EOF
  chmod +x "$SANDBOX/bin/gen"
  scaffold_conf '{"app": {"repo": "mono", "path": "apps/{name}", "run": ["gen", "{name}"]}}'
  cp "$REAL_MAP" "$SANDBOX/before.json"
  run "$PM" add zeta --type app --scaffold
  assert_failure
  [ ! -e "$REPO/apps/zeta" ]
  cmp "$REAL_MAP" "$SANDBOX/before.json"
}

@test "refused: a git template that uses submodules" {
  src="$SANDBOX/sub-src"
  git init -q -b main "$src"
  echo '[submodule "x"]' > "$src/.gitmodules"
  git -C "$src" -c user.name=t -c user.email=t@t add .
  git -C "$src" -c user.name=t -c user.email=t@t commit -q -m seed
  scaffold_conf "{\"infra\": {\"git\": \"$src\", \"dest\": \"$SANDBOX/repos\"}}"
  refused omega --type infra --scaffold
  assert_refusal_contains 'submodules'
  [ ! -e "$SANDBOX/repos/omega" ]
}
