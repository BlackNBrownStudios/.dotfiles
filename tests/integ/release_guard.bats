#!/usr/bin/env bats
# release-guard.py: no agent session cuts a release (ucp-2709 P15). The origin is a fixture bare
# repo holding v0.5.2, so the re-send check runs a real `git ls-remote`; nothing reaches GitHub.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  GUARD="$ROOT/.claude/hooks/release-guard.py"
  T="$BATS_TEST_TMPDIR"
  g() { git -c user.name=t -c user.email=t@t "$@" >/dev/null 2>&1; }
  g init --bare -b main "$T/origin.git"
  g init -b main "$T/game"
  g -C "$T/game" commit --allow-empty -m init
  g -C "$T/game" remote add origin "$T/origin.git"
  g -C "$T/game" tag v0.5.2
  g -C "$T/game" push origin main v0.5.2
  g -C "$T/game" branch fix-v1.2-bug
  mkdir -p "$T/game/scripts/release"
  printf '{"paths": {"%s": "game"}}' "$T/game" >"$T/project-map.json"
  export PROJECT_MAP_FILE="$T/project-map.json"
}

at() { jq -nc --arg c "$2" --arg d "$1" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'release-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the design's probe: a release tag made and pushed from a session is denied" {
  run at "$T/game" 'git tag v0.0.0-guard && git push origin v0.0.0-guard'
  denied
  assert_output --partial 'cut.yml'
  assert_output --partial 'gh workflow run release.yml --ref <tag> -f tag=<tag>'
}

@test "every way to make or push a release tag is denied" {
  local c
  for c in 'git tag v0.5.5' 'git tag -a v0.5.5 -m "cut"' 'git tag -am cut v0.5.5' 'git tag -s v0.5.5-dodginballs1' \
           'git tag someapp-v1.9.1' 'git tag --no-sign v0.5.5' 'git -C . tag v0.5.5' \
           'git push origin v0.5.5' 'git push origin refs/tags/v0.5.5' 'git push origin HEAD:refs/tags/v0.5.5' \
           'git push origin tag v0.5.5' 'git push --tags' 'git push origin main --follow-tags' 'git push --mirror' \
           'git push origin :refs/tags/v0.5.2' 'git push --delete origin v0.5.2' \
           'bash -c "git push origin v0.5.5"' 'cd /tmp && cd - && git push origin v0.5.5' 'timeout 60 git push --tags' \
           'gh release create v0.5.5' 'gh release create v0.5.5 --title x --notes y' \
           "git push origin 'refs/tags/*'" "git push origin 'refs/tags/*:refs/tags/*'" 'git tag -a v0.5.5 -m -l' \
           "timeout 120 bash -c 'git tag v0.5.5 && git push origin v0.5.5'" 'nice -n 5 git push --tags' 'setsid git push origin v0.5.5' \
           'gh api repos/o/game/git/refs -f ref=refs/tags/v0.5.5 -f sha=abc' 'gh api -X PATCH repos/o/game/git/refs/tags/v0.5.2 -f sha=abc' \
           'gh api repos/o/game/git/tags -f tag=v0.5.5 -f object=abc' 'gh api repos/o/game/releases -f tag_name=v9.9.9' \
           'gh api repos/o/game/releases --input -'; do
    run at "$T/game" "$c"
    denied
  done
}

@test "a tag push with --repo, or a push flag git takes by its prefix, is denied: git reads the first positional as the remote (ar-8660)" {
  local c
  for c in 'git push --repo=origin origin v0.5.5' 'git push --repo origin origin v0.5.5' 'git push --repo origin origin tag v0.5.5' \
           'git push --repo=origin origin HEAD:refs/tags/v0.5.5' 'git push --repo=origin -- origin v0.5.5' 'git push --repo=origin --tags' \
           'git push --rep=origin origin v0.5.5' 'git push --tag' 'git push --mir' 'git push origin main --follow' 'git push -uo ci.skip origin v0.5.5'; do
    run at "$T/game" "$c"
    denied
  done
  run at "$T/game" 'git push --repo=origin origin main'
  allowed
}

@test "a cut by workflow or script, and the untested override, are denied" {
  local c
  for c in 'gh workflow run cut.yml -f version=0.5.5 -f sha=abc' 'gh workflow run .github/workflows/cut.yml' \
           'gh workflow run cut-binks.yml -R o/platform --ref develop -f version=1.13.2' \
           'scripts/release/ship.sh all' './scripts/release/ship.sh v0.5.5' 'bash scripts/release/ship.sh all' \
           'scripts/release/release.sh v0.5.5 linux' 'scripts/release/publish.sh 0.5.5' 'scripts/release.sh v0.5.5 linux' 'scripts/publish.sh 0.5.5' 'infra/scripts/release.sh someapp 1.0.0' \
           'cd scripts/release && ./ship.sh all' 'bash -o errexit scripts/release/ship.sh all' 'source scripts/release/ship.sh all' \
           'RELEASE_UNTESTED="red Multi" scripts/release/release-gate.sh v0.5.2' 'export RELEASE_UNTESTED=x' 'env RELEASE_UNTESTED=x make' \
           'gh workflow run release.yml -f tag=v0.5.2 -f untested-reason="Multi red"' 'gh workflow run 12345' \
           'gh workflow run Cut -f version=0.5.5' 'gh workflow run "Release (tag)"' 'gh workflow run cut.yml --ref main -f version=0.0.0-test' \
           'gh workflow run release.yml -ftag=v0.5.2 -funtested-reason=x' 'gh workflow run release.yml -f tag=v0.5.2 -f=untested-reason=x' \
           'gh workflow run release.yml -ftag=v9.9.9' 'gh workflow run release.yml -rv9.9.9 -f tag=v0.5.2' 'gh workflow run phone-release.yml -f tag=v0.5.2 -rmain'; do
    run at "$T/game" "$c"
    denied
  done
}

@test "platform's deploy.sh is denied in every form that pushes the release tags (ar-13487)" {
  local c
  for c in 'scripts/release/deploy.sh ship' 'scripts/release/deploy.sh ship all' './scripts/release/deploy.sh ship web' \
           'bash scripts/release/deploy.sh ship all' 'cd scripts/release && ./deploy.sh ship all' \
           'timeout 600 scripts/release/deploy.sh ship all' 'scripts/release/deploy.sh ship all --prepare' \
           'scripts/release/deploy.sh ship all # --dry-run' 'scripts/release/deploy.sh ship all; echo --dry-run' \
           'scripts/release/deploy.sh --resume ship all --prepare' 'scripts/release/deploy.sh all minor --dry-run=false' \
           'bash -o errexit scripts/release/deploy.sh ship all' 'bash -eo pipefail scripts/release/deploy.sh ship all' \
           'source scripts/release/deploy.sh ship all' '. scripts/release/deploy.sh ship all' \
           'scripts/release/deploy.sh all minor' 'scripts/release/deploy.sh web patch --resume' 'scripts/release/deploy.sh'; do
    run at "$T/game" "$c"
    denied
    assert_output --partial '--prepare'
  done
  # run from its own directory the command holds no other word the prefilter looks for
  run at "$T/game/scripts/release" './deploy.sh ship all'
  denied
}

@test "platform's deploy.sh still prepares and previews a release, and another deploy.sh is not read" {
  local c
  for c in 'scripts/release/deploy.sh all minor --prepare' 'bash scripts/release/deploy.sh web patch --supersede --prepare' \
           'scripts/release/deploy.sh all minor --dry-run' 'scripts/release/deploy.sh ship all --dry-run' \
           'scripts/deploy.sh ship' 'cat scripts/release/deploy.sh' 'rg ship scripts/release/deploy.sh'; do
    run at "$T/game" "$c"
    allowed
  done
}

@test "an API dispatch of a cut or release workflow, or one named by id, is denied; an ordinary one passes (ar-4040)" {
  local c
  # a cut has no allowed form, whatever spelling of the file GitHub may resolve
  for c in 'gh api -X POST repos/o/r/actions/workflows/cut.yml/dispatches -f ref=main' \
           'gh api -X POST repos/o/r/actions/workflows/CUT.yml/dispatches -f ref=main' \
           'gh api -X POST repos/o/r/actions/workflows/cut%2Eyml/dispatches -f ref=main' \
           'gh api -X POST repos/o/r/actions/workflows/cut-binks.yml/dispatches -f ref=develop'; do
    run at "$T/game" "$c"
    denied
    assert_output --partial 'cut a release'
    refute_output --partial 'gh workflow run <file>.yml'
  done
  for c in 'gh api repos/o/r/actions/workflows/release.yml/dispatches -f ref=v0.5.2 -f inputs[tag]=v0.5.2' \
           'gh api repos/o/r/actions/workflows/Release.YML/dispatches -f ref=v0.5.2' \
           'gh api --method POST repos/o/r/actions/workflows/12345/dispatches -f ref=main' \
           'curl -X POST https://api.github.com/repos/o/r/actions/workflows/steam.yml/dispatches -d @in.json'; do
    run at "$T/game" "$c"
    denied
    assert_output --partial 'gh workflow run <file>.yml'
  done
  run at "$T/game" 'gh api -X POST repos/o/r/actions/workflows/checks.yml/dispatches -f ref=main'
  allowed
  run at "$T/game" 'gh api repos/o/r/actions/workflows/cut.yml'
  allowed
}

@test "a release workflow is allowed only as a re-send of a tag already on origin" {
  run at "$T/game" 'gh workflow run release.yml -f tag=v0.5.2'
  allowed
  # the form the deny message and release.md give
  run at "$T/game" 'gh workflow run release.yml --ref v0.5.2 -f tag=v0.5.2'
  allowed
  run at "$T/game" 'gh workflow run steam.yml --ref v0.5.2 -f game=dodginballs -f run-id=1'
  allowed
  run at "$T/game" 'gh -R o/game workflow run release.yml -f tag=v0.5.2 -f game=x'
  allowed
  # the release skill's upload step: steam.yml takes a release.yml run, which built an existing tag
  run at "$T/game" 'gh workflow run steam.yml -f run-id=44630195233 -f game=dodginballs -f build=game -f steam-branch=beta'
  allowed
  run at "$T/game" 'gh workflow run steam.yml -f game=dodginballs -f steam-branch=beta'
  denied
  run at "$T/game" 'gh workflow run steam.yml -f run-id=1 -f untested-reason=red'
  denied
  run at "$T/game" 'gh workflow run release.yml -f tag=v9.9.9'
  denied
  assert_output --partial 'v9.9.9, a release tag not on origin'
  run at "$T/game" 'gh workflow run release.yml --ref main'
  denied
  assert_output --partial 'names no existing tag'
  run at "$T/game" 'gh workflow run phone-release.yml -f tag=v0.5.2 --ref v9.9.9'
  denied
  # an origin that does not answer cannot tell a re-send from a cut
  git -C "$T/game" remote set-url origin "$T/gone.git"
  run at "$T/game" 'gh workflow run release.yml -f tag=v0.5.2'
  denied
  assert_output --partial 'origin did not answer'
}

@test "a phone or iOS release dispatch must run on the tag it names, which its game job requires" {
  # ar-2536: --ref main (or no --ref) passed the tag check, and release-game.yml refused the run
  local c
  for c in 'gh workflow run phone-release.yml --ref main -f tag=v0.5.2 -f game=dodginballs' \
           'gh workflow run phone-release.yml -f tag=v0.5.2 -f game=dodginballs' \
           'gh workflow run ios-release.yml -f tag=v0.5.2' 'gh workflow run ios-release.yml --ref=main -f tag=v0.5.2' \
           'gh workflow run ios-release.yml --ref v0.5.2' 'gh workflow run phone-release.yml --ref v0.5.2 --ref main -f tag=v0.5.2'; do
    run at "$T/game" "$c"
    denied
    assert_output --partial 'refuses'
  done
  run at "$T/game" 'gh workflow run phone-release.yml --ref v0.5.2 -f tag=v0.5.2 -f game=dodginballs -f track=none'
  allowed
  run at "$T/game" 'gh workflow run ios-release.yml --ref refs/tags/v0.5.2 -f tag=v0.5.2'
  allowed
  # gh takes the last --ref
  run at "$T/game" 'gh workflow run phone-release.yml --ref main --ref v0.5.2 -f tag=v0.5.2'
  allowed
  # attached short flags read as gh reads them (ar-4040)
  run at "$T/game" 'gh workflow run phone-release.yml -rv0.5.2 -ftag=v0.5.2 -fgame=dodginballs'
  allowed
}

@test "a write to a GitHub Actions variable is denied, and says to ask" {
  local c
  for c in 'gh variable set CI_POOL_SHARDS --body 2' 'gh variable set CI_POOL_CAP -R o/r --body 19' 'gh variable delete CI_POOL_CAP' \
           'gh variable set X --org o --body 1' 'gh api -X PATCH repos/o/r/actions/variables/CI_POOL_CAP -f value=19' \
           'gh api repos/o/r/actions/variables -f name=X -f value=1' 'gh api -X PATCH /repositories/1/actions/variables/X -f value=1' \
           'gh api -X DELETE /organizations/1/actions/variables/X' 'timeout 9 gh variable set X --body 1' \
           'curl -X PATCH https://api.github.com/repos/o/r/actions/variables/X -d @v.json'; do
    run at "$T/game" "$c"
    denied
    assert_output --partial 'would change a GitHub Actions variable'
  done
}

@test "writes to rulesets, environments and keys are denied; reads pass" {
  local c
  for c in 'gh api -X PUT repos/o/r/rulesets/27685858 --input r.json' 'gh api -X PUT repos/o/unity-core-playground/rulesets/27685858 --input key.json' 'gh api repos/o/r/rulesets -f name=x' \
           'gh api --method DELETE repos/o/r/environments/cut' 'gh api -X POST repos/o/r/keys -f key=ssh-ed25519' \
           'curl -X PATCH https://api.github.com/repos/o/r/rulesets/1 -d @r.json' 'gh repo deploy-key add k.pub -w' \
           'gh repo deploy-key delete 123' 'gh secret set STEAM_TOKEN --env cut' 'gh variable set GATE -e cut --body off' \
           'gh secret delete X --env=steam'; do
    run at "$T/game" "$c"
    denied
  done
  for c in 'gh api repos/o/r/rulesets' 'gh api repos/o/r/environments/steam' 'gh api repos/o/r/keys' 'gh repo deploy-key list' \
           'gh api -X POST repos/o/r/issues -f title=keys' 'curl -X POST https://example.com/keys' 'gh secret set NPM_TOKEN' \
           'gh variable list -e cut' 'gh variable list' 'gh variable get CI_POOL_CAP' 'gh api repos/o/r/actions/variables' \
           'gh api repos/o/r/git/refs -f ref=refs/heads/fix -f sha=abc' 'gh api repos/o/r/git/refs/tags/v0.5.2'; do
    run at "$T/game" "$c"
    allowed
  done
}

@test "a gh short option gets one verdict attached to its value or apart from it (ar-13593)" {
  # other is a clone whose origin has no v0.5.2, so -R decides the release verdict
  g init --bare -b main "$T/other.git"
  g init -b main "$T/other"
  g -C "$T/other" remote add origin "$T/other.git"
  printf '{"paths": {"%s": "game", "%s": "other"}}' "$T/game" "$T/other" >"$T/project-map.json"
  local pair spaced
  for pair in 'gh secret set X -e prod|gh secret set X -eprod' 'gh secret set X -e prod|gh secret set X -e=prod' \
              'gh secret set X -u -e prod|gh secret set X -ueprod' 'gh secret delete X -e prod|gh secret delete X -eprod' \
              'gh variable set X -e prod -b 1|gh variable set X -eprod -b1' 'gh -e prod secret set X|gh -eprod secret set X' \
              'gh release create v0.5.2 -R o/other|gh release create v0.5.2 -Ro/other' \
              'gh release create v0.5.2 -R o/other|gh release create v0.5.2 -R=o/other' \
              'gh release create v0.5.2 -d -R o/other|gh release create v0.5.2 -dRo/other' \
              'gh -R o/other release create v0.5.2|gh -Ro/other release create v0.5.2' \
              'gh release create v0.5.2 -d -R o/other|gh release -dR create o/other v0.5.2' \
              'gh release create -n -t v9.9.9|gh release create -n-t v9.9.9' \
              'gh workflow run release.yml -R o/other -f tag=v0.5.2|gh workflow run release.yml -Ro/other -ftag=v0.5.2' \
              'gh repo deploy-key -t x add k.pub|gh repo deploy-key -tx add k.pub' \
              'gh api repos/o/game/git/tags -f tag=v0.5.5 -f object=abc|gh api repos/o/game/git/tags -ftag=v0.5.5 -fobject=abc'; do
    run at "$T/game" "${pair%%|*}"
    denied
    spaced="$output"
    run at "$T/game" "${pair#*|}"
    denied
    assert_output "$spaced"
  done
  # --json takes no value, so the word after it is the workflow
  for pair in 'gh workflow run --json cut.yml' 'gh workflow run --json release.yml -f tag=v9.9.9'; do
    run at "$T/game" "$pair"
    denied
  done
  # the same letters inside another option's value, or naming a repo that has the tag, stay allowed
  for pair in 'gh release create v0.5.2 -R o/game|gh release create v0.5.2 -Ro/game' \
              'gh secret set X -b prod -R o/r|gh secret set X -bprod -Ro/r' 'gh secret set X -b xe|gh secret set X -bxe'; do
    run at "$T/game" "${pair%%|*}"
    allowed
    run at "$T/game" "${pair#*|}"
    allowed
  done
}

@test "negative control: ordinary pushes, tags and reruns pass" {
  local c
  for c in 'git push origin HEAD' 'git push -u origin feat/x' 'git push origin fix-v1.2-bug' 'git tag -l "v*"' 'git tag --contains HEAD' \
           'git tag -d v0.5.5' 'git tag wip-snapshot' 'git tag --list' 'git ls-remote --tags origin' 'gh run rerun 44630195233 --failed' \
           'gh workflow run checks.yml --ref main' 'scripts/shots/publish.sh site v1' 'scripts/release/release-gate.sh v0.5.2' \
           'rg RELEASE_UNTESTED scripts/' 'gh release view v0.5.2' 'gh release create v0.5.2 --notes x' 'git log --tags' \
           "git push origin 'refs/heads/*'" 'timeout 60 git push origin HEAD' "timeout 60 bash -c 'git push origin HEAD'" 'gh workflow run checks' \
           'gh api repos/o/game/releases -f tag_name=v0.5.2 -f name=x' 'git tag -m "-l" wip-x'; do
    run at "$T/game" "$c"
    allowed
  done
}

@test "a branch pushed to a new name that looks like a release tag makes a branch and passes; a tag name stays denied (ar-11899)" {
  local c
  for c in 'git push -u origin HEAD:fix-v1.2-bug' 'git push origin main:agent-v2.0-port' 'git push origin fix-v1.2-bug:fix-v1.3-bug'; do
    run at "$T/game" "$c"
    allowed
  done
  # The name is a tag here or on origin, git writes the tag; a tag source, a refs/tags/ target and a delete are tags too.
  g -C "$T/game" tag v0.6.0
  for c in 'git push origin HEAD:v0.5.2' 'git push origin main:v0.6.0' 'git push origin v0.5.2:v0.9.0' 'git push origin HEAD:refs/tags/v0.9.0' \
    'git push origin :v0.9.0'; do
    run at "$T/game" "$c"
    denied
  done
  # The tag is on the remote pushed to, not on origin: that remote decides.
  g init --bare -b main "$T/forge.git"
  g -C "$T/game" remote add forge "$T/forge.git"
  g -C "$T/game" push forge refs/tags/v0.6.0
  g -C "$T/game" tag -d v0.6.0
  run at "$T/game" 'git push forge +HEAD:v0.6.0'
  denied
  run at "$T/game" 'git push origin HEAD:v0.6.0'
  allowed
}

@test "a remote that reads as an option is never run by the tag probe and keeps the deny; one probe covers every branch spec (ar-11925)" {
  run at "$T/game" "git push -- '--upload-pack=touch $T/pwned' HEAD:fix-v1.4-bug"
  denied
  [ ! -e "$T/pwned" ]
  run at "$T/game" 'git push origin HEAD:a-v1.0 HEAD:b-v1.0 HEAD:c-v1.0'
  allowed
  run at "$T/game" 'git push origin HEAD:a-v1.0 HEAD:b-v1.0 HEAD:v0.5.2'
  denied
}
