#!/usr/bin/env bats
# release-state: pinned is read from the fetched remote branch, live from the cluster, and a
# failed probe says unknown. kubectl is a stub that prints $KUBE_IMAGE, a tab and $KUBE_READY
# ready replicas (empty for 0, as the API omits it), or fails on KUBE_FAIL=1; gh is a stub that
# prints $GH_REPLY (or fails on GH_FAIL=1); the "remote" is a bare repo in the sandbox, so fetch is real git. The store probes sign and fetch through
# .local/lib/store-auth.sh, which store_sales.bats shares, so a change to it picks both files.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/store'
  sandbox_init basic
  load 'release_state/common'
  release_state_setup
}

row() { jq -c --arg id "$1" '.rows[] | select(.id == $id)' "$RELEASE_STATE_DIR/state.json"; }
field() { row "$1" | jq -r "$2"; }

@test "GUARD: release-state is executable" {
  [ -x "$RS" ]
}

@test "pinned comes from the fetched remote branch, not the lagging local checkout" {
  push_pin v1.1.0
  export KUBE_IMAGE=reg/web:v1.1.0
  run "$RS" refresh
  assert_success
  # Negative control: the local checkout still says v1.0.0.
  run git -C "$CLONE" show HEAD:apps/web/helmrelease.yaml
  assert_output --partial 'tag: v1.0.0'
  [ "$(field web-prod .pinned.value)" = v1.1.0 ]
  [ "$(field web-prod .status)" = ok ]
}

@test "a target with no branch reads origin's default branch even when origin/HEAD names another remote" {
  # home-config's clone points origin/HEAD at forgejo/master; fetching "origin forgejo/master" failed.
  git -C "$CLONE" remote add mirror "$ORIGIN"
  git -C "$CLONE" fetch -q mirror
  git -C "$CLONE" symbolic-ref refs/remotes/origin/HEAD refs/remotes/mirror/main
  run "$RS" refresh
  assert_success
  [ "$(field web-preview .pinned.source)" = "infra:origin/main:apps/web/kustomization.yaml" ]
  # The registry's repo and path ride beside source, so no reader parses it (hub_core::app_flags).
  [ "$(field web-preview '[.pinned.repo, .pinned.path] | join(" ")')" = "infra apps/web/kustomization.yaml" ]
  [ "$(field web-preview .pinned.value)" = pre-abc ]
  [ "$(field web-preview .pinned.error)" = null ]
}

@test "pinned reads the remote the branch tracks, not a lagging origin mirror" {
  # home-config's master tracks forgejo, which Flux syncs; origin is a GitHub mirror that lagged
  # two pins behind and read as drift (ar-2575).
  local forge="$SANDBOX/forge.git" tmp="$SANDBOX/forge-pusher"
  git clone -q --bare "$ORIGIN" "$forge"
  git clone -q "$forge" "$tmp" 2>/dev/null
  git -C "$tmp" config user.email t@t; git -C "$tmp" config user.name t
  printf 'spec:\n  values:\n    image:\n      tag: v1.2.0\n' > "$tmp/apps/web/helmrelease.yaml"
  git -C "$tmp" add -A; git -C "$tmp" commit -qm bump; git -C "$tmp" push -q origin main 2>/dev/null
  git -C "$CLONE" remote add forge "$forge"
  git -C "$CLONE" config branch.main.remote forge
  export KUBE_IMAGE=reg/web:v1.2.0
  run "$RS" refresh
  assert_success
  # Negative control: origin still pins v1.0.0, so reading it would be drift.
  run git -C "$ORIGIN" show main:apps/web/helmrelease.yaml
  assert_output --partial 'tag: v1.0.0'
  [ "$(field web-prod .pinned.source)" = "infra:forge/main:apps/web/helmrelease.yaml" ]
  [ "$(field web-prod .pinned.value)" = v1.2.0 ]
  [ "$(field web-prod .status)" = ok ]
  # The fetch goes to the tracked remote too: it gone, the pin is unknown though origin answers.
  git -C "$CLONE" remote set-url forge "$SANDBOX/gone.git"
  "$RS" refresh >/dev/null
  [ "$(field web-prod .pinned.error)" = 'fetch failed' ]
}

@test "live differing from pinned is drift, and check names it once past grace" {
  export KUBE_IMAGE=reg/web:v0.9.0
  "$RS" refresh >/dev/null
  [ "$(field web-prod .status)" = drift ]
  run "$RS" check --grace 30
  assert_success
  # Age the drift two minutes instead of waiting for it.
  jq '.rows |= map(if .drift_since then .drift_since -= 120 else . end)' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s"
  mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  run "$RS" check --grace 1
  assert_failure
  assert_output --partial 'DRIFT web web-prod: pinned v1.0.0 live v0.9.0'
}

@test "link facts: a deploy marker in a workflow's code flags it, in a comment it does not" {
  mkdir -p "$CLONE/.github/workflows"
  printf 'name: Checks\njobs:\n  t:\n    runs-on: [self-hosted, light]  # a runner pod (home-config apps/arc)\n    steps:\n      # stubs home-config and kubectl apply\n      - run: scripts/test_roll.sh\n' > "$CLONE/.github/workflows/checks.yml"
  printf 'name: Bump\njobs:\n  t:\n    steps:\n      - run: scripts/home-config-bump.sh\n' > "$CLONE/.github/workflows/bump.yml"
  printf 'name: Roll\njobs:\n  t:\n    steps:\n      - run: echo "rolling #42" && kubectl apply -f k8s  # live\n' > "$CLONE/.github/workflows/roll.yml"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm wf; git -C "$CLONE" push -q origin main 2>/dev/null
  git -C "$CLONE" remote set-head origin main
  run "$RS" refresh
  assert_success
  assert_equal "$(jq -c '[.links.workflows.infra.files[] | [.path, .deploy]]' "$RELEASE_STATE_DIR/state.json")" '[[".github/workflows/bump.yml",true],[".github/workflows/checks.yml",false],[".github/workflows/roll.yml",true]]'
}

@test "link facts: a long deploy workflow writes no broken pipe when SIGPIPE is ignored, as under systemd" {
  mkdir -p "$CLONE/.github/workflows"
  { printf 'name: Ship\njobs:\n  t:\n    steps:\n      - run: kubectl apply -f k8s\n'
    for i in $(seq 1 6000); do printf '      - run: echo step %s padding padding\n' "$i"; done
  } > "$CLONE/.github/workflows/ship.yml"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm wf; git -C "$CLONE" push -q origin main 2>/dev/null
  git -C "$CLONE" remote set-head origin main
  trap '' PIPE
  run --separate-stderr "$RS" refresh
  trap - PIPE
  assert_success
  refute_regex "$stderr" 'Broken pipe'
  assert_equal "$(jq -c '[.links.workflows.infra.files[] | [.path, .deploy]]' "$RELEASE_STATE_DIR/state.json")" '[[".github/workflows/ship.yml",true]]'
}

@test "link facts: an archived lab project has no version links, a current one with no roadmap still errs" {
  # back: restored to current/ with a stale archived/ copy left behind, so it is current
  mkdir -p "$SANDBOX/lab/current/web" "$SANDBOX/lab/archived/oldapp" "$SANDBOX/lab/current/back" "$SANDBOX/lab/archived/back"
  jq '.trackers.web.lab = "bnb" | .trackers.oldapp = {"type": "app", "lab": "bnb"} | .trackers.gone = {"type": "app", "lab": "bnb"}
      | .trackers.back = {"type": "app", "lab": "bnb"}' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  cat > "$SANDBOX/bin/notes" <<EOF
#!/usr/bin/env bash
case "\$*" in
  "--profile bnb path projects") echo "$SANDBOX/lab/current/" ;;
  "--profile bnb projects --roadmap web --json" | "--profile bnb projects --roadmap back --json") echo '[]' ;;
  *) exit 1 ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  run "$RS" refresh
  assert_success
  assert_equal "$(jq -c '.links.versions | to_entries | map([.key, .value.error]) | sort' "$RELEASE_STATE_DIR/state.json")" \
    '[["back",null],["gone","notes projects --roadmap did not answer"],["web",null]]'
}

@test "provenance: link facts mark each lab version, so the link checks skip a legacy one" {
  mkdir -p "$SANDBOX/lab/current/web"
  jq '.trackers.web.lab = "bnb"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  cat > "$SANDBOX/bin/notes" <<EOF2
#!/usr/bin/env bash
case "\$*" in
  "--profile bnb path projects") echo "$SANDBOX/lab/current/" ;;
  "--profile bnb projects --roadmap web --json")
    echo '[{"version":"v0.9.0","state":"shipped"},{"version":"v1.0.0","state":"shipped"},{"version":"v1.1.0","state":"shipped"},{"version":"v1.2.0","state":"current"}]' ;;
  *) exit 1 ;;
esac
EOF2
  chmod +x "$SANDBOX/bin/notes"
  run "$RS" refresh
  assert_success
  # web's line starts at v1.0.0: below it legacy, its own core flow, a later one with no tagger outside.
  assert_equal "$(jq -c '[.links.versions.web.list[] | [.version, .provenance]]' "$RELEASE_STATE_DIR/state.json")" \
    '[["v0.9.0","legacy"],["v1.0.0","flow"],["v1.1.0","outside"]]'
  # Negative control: with no releaseFrom every lab version is legacy.
  jq 'del(.trackers.web.releaseFrom)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh
  assert_success
  assert_equal "$(jq -c '[.links.versions.web.list[].provenance] | unique' "$RELEASE_STATE_DIR/state.json")" '["legacy"]'
}

@test "drift_since carries across refreshes while the same drift holds" {
  export KUBE_IMAGE=reg/web:v0.9.0
  "$RS" refresh >/dev/null
  jq '.rows |= map(if .id == "web-prod" then .drift_since = 1000 else . end)' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s"
  mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  "$RS" refresh >/dev/null
  [ "$(field web-prod .drift_since)" = 1000 ]
  # A different live value is a new drift.
  export KUBE_IMAGE=reg/web:v0.8.0
  "$RS" refresh >/dev/null
  [ "$(field web-prod .drift_since)" != 1000 ]
}

@test "a failed kubectl probe is unknown, never the last good value" {
  "$RS" refresh >/dev/null
  [ "$(field web-prod .live.value)" = v1.0.0 ]
  KUBE_FAIL=1 "$RS" refresh >/dev/null
  [ "$(field web-prod .status)" = unknown ]
  [ "$(field web-prod .live.value)" = null ]
  [ "$(field web-prod .live.error)" = 'kubectl get failed' ]
}

@test "a failed fetch is unknown even though a remote-tracking ref exists" {
  "$RS" refresh >/dev/null
  git -C "$CLONE" remote set-url origin "$SANDBOX/gone.git"
  "$RS" refresh >/dev/null
  [ "$(field web-prod .status)" = unknown ]
  [ "$(field web-prod .pinned.error)" = 'fetch failed' ]
}

@test "a kustomize images block picks the newTag of the named image" {
  export KUBE_IMAGE=reg/web:pre-abc
  "$RS" refresh >/dev/null
  [ "$(field web-preview .pinned.value)" = pre-abc ]
  [ "$(field web-preview .status)" = ok ]
}

@test "a kustomize digest pin reads as the short digest the live probe reports, over a tag beside it" {
  local dg=sha256:6d2f5998ffb86869bd594f37b8f20bf7036ccfb5f9750e3ea5a49b3ce48d3cd2
  printf 'images:\n  - name: reg/web\n    newTag: pre-abc\n    digest: "%s"  # sha-abc\n  - name: reg/other\n    digest: sha256:0000000000000000\nresources: []\n' "$dg" \
    > "$CLONE/apps/web/kustomization.yaml"
  git -C "$CLONE" commit -qam digest; git -C "$CLONE" push -q origin main 2>/dev/null
  export KUBE_IMAGE="reg/web@$dg"
  "$RS" refresh >/dev/null
  [ "$(field web-preview .pinned.value)" = sha256:6d2f5998ffb8 ]
  [ "$(field web-preview .live.value)" = sha256:6d2f5998ffb8 ]
  [ "$(field web-preview .status)" = ok ]
  [ "$(field web-preview .pinned.prev)" = pre-abc ]
}

@test "a latest image on prod is floating, and check fails on it" {
  export KUBE_IMAGE=reg/web:latest
  push_pin latest
  "$RS" refresh >/dev/null
  [ "$(field web-prod .status)" = floating ]
  run "$RS" check
  assert_failure
  assert_output --partial 'FLOATING web web-prod'
}

@test "a declared telemetry watch with no definition reads missing, and check leaves it to hub releases check" {
  write_map '"telemetry": ["web-health"]'
  "$RS" refresh >/dev/null
  [ "$(field web-prod '.telemetry[0].state')" = missing ]
  run "$RS" check
  assert_success
  refute_output --partial 'TELEMETRY'
  echo "severity: urgent" > "$WATCH_DIR/web-health.yaml"
  echo OK > "$WATCH_STATE_DIR/web-health.state"
  "$RS" refresh >/dev/null
  [ "$(field web-prod '.telemetry[0].state')" = OK ]
  [ "$(field web-prod '.telemetry[0].severity')" = urgent ]
}

@test "a declared telemetry watch set aside as .yaml.paused reads paused, not missing" {
  write_map '"telemetry": ["web-health"]'
  : > "$WATCH_DIR/web-health.yaml.paused"
  "$RS" refresh >/dev/null
  [ "$(field web-prod '.telemetry[0].state')" = paused ]
}

@test "an app with no targets gets a release row: its tag, or unreleased" {
  "$RS" refresh >/dev/null
  [ "$(field lonely .status)" = unreleased ]
  [ "$(field lonely .channel)" = release ]
}

@test "a subset refresh replaces that project's rows and keeps the rest" {
  "$RS" refresh >/dev/null
  KUBE_FAIL=1 "$RS" refresh lonely >/dev/null
  [ "$(field web-prod .status)" = ok ]
  [ "$(jq '.rows | length' "$RELEASE_STATE_DIR/state.json")" = 4 ]
}

@test "refresh publishes its runner outcome, so agentctl never promotes PENDING to STALLED" {
  # An inherited AGENTCTL_NAME (another runner's unit) must not take the outcome.
  export AGENTCTL_STATE_DIR="$SANDBOX/agentctl-state" AGENTCTL_NAME=other-runner
  mkdir -p "$AGENTCTL_STATE_DIR/release-state"
  printf PENDING > "$AGENTCTL_STATE_DIR/release-state/last-outcome"
  run "$RS" refresh
  assert_success
  assert_output --partial '4 rows, '
  [ "$(cat "$AGENTCTL_STATE_DIR/release-state/last-outcome")" = WORKED ]
  run grep -c 'outcome=WORKED 4 rows' "$AGENTCTL_STATE_DIR/release-state/activity.log"
  assert_output 1
  [ ! -e "$AGENTCTL_STATE_DIR/other-runner" ]
  # Negative control: show and check are not passes and leave the outcome alone.
  printf PENDING > "$AGENTCTL_STATE_DIR/release-state/last-outcome"
  "$RS" show >/dev/null
  "$RS" check >/dev/null || true
  [ "$(cat "$AGENTCTL_STATE_DIR/release-state/last-outcome")" = PENDING ]
}

@test "a refresh with no registry is FAILED with its reason and keeps the last snapshot" {
  export AGENTCTL_STATE_DIR="$SANDBOX/agentctl-state"
  "$RS" refresh >/dev/null
  rm -f "$PROJECT_MAP_FILE"
  run "$RS" refresh
  assert_failure
  [ "$(cat "$AGENTCTL_STATE_DIR/release-state/last-outcome")" = FAILED ]
  run tail -1 "$AGENTCTL_STATE_DIR/release-state/activity.log"
  assert_output --partial "outcome=FAILED why: no registry at $PROJECT_MAP_FILE"
  [ "$(jq '.rows | length' "$RELEASE_STATE_DIR/state.json")" = 4 ]
}

@test "an old snapshot fails check as stale" {
  "$RS" refresh >/dev/null
  jq '.generated_epoch -= 7200' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  run "$RS" check
  assert_failure
  assert_output --partial 'STALE snapshot is 120m old'
}

@test "show lists drift before ok" {
  export KUBE_IMAGE=reg/web:v0.9.0
  "$RS" refresh >/dev/null
  run "$RS" show
  assert_success
  sed -n 3p <<<"$output" | grep -Eq ' drift .*none declared$'
}

@test "doctor 4c names a malformed target and a duplicate id" {
  cat > "$PROJECT_MAP_FILE" <<EOF
{
  "channels": { "prod": "prod", "beta": "beta" },
  "paths": { "$CLONE": "infra", "$CODE": "code" },
  "trackers": {
    "infra": { "system": "none" },
    "web": { "repo": "infra", "type": "app", "targets": [
      {"id": "Bad Id", "channel": "prod", "pinned": {"repo": "infra"}},
      {"id": "dup", "channel": "staging", "pinned": {"tag": true}, "live": {"k8s": {"context": "c"}}, "deps": ["ghost"]},
      {"id": "dup", "channel": "prod", "pinned": {"tag": true}}
    ]}
  }
}
EOF
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_failure
  assert_output --partial 'target "Bad Id": id must be lowercase'
  assert_output --partial 'target "Bad Id": pinned needs {tag: true}, {deployed: true}, {deployed: "manual", reason} or repo and path'
  assert_output --partial 'target "dup": channel "staging" is not one of beta|prod'
  assert_output --partial 'target "dup": live needs k8s'
  assert_output --partial 'dep "ghost" is not a registered project'
  assert_output --partial 'deploy target id "dup" is used 2 times'
}

# changelog: what a tag shipped

# ship <subject> <tag> - one commit, then the tag on it (local only: changelog reads local tags).
ship() {
  echo "$1" >> "$CLONE/log.txt"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm "$1"
  git -C "$CLONE" tag "$2"
}

cl() { "$RS" changelog --json "$@"; }

@test "changelog: a tag's CHANGELOG.md section, and only that section" {
  cat > "$CLONE/CHANGELOG.md" <<'MD'
# Changelog

## [1.1.0] - 2026-02-01

### Added

- the second thing

```sh
# a comment in a fence is not a heading
```

## [1.1.01] - 2026-01-15

- a version that only starts like 1.1.0

## 1.0.0

- the first thing
MD
  ship "first (#1)" web-v1.0.0
  ship "second (#2)" web-v1.1.0
  run cl web web-v1.1.0
  assert_success
  [ "$(jq -r .source <<<"$output")" = CHANGELOG.md ]
  [ "$(jq -r .prev <<<"$output")" = web-v1.0.0 ]
  jq -r .text <<<"$output" > "$SANDBOX/text"
  grep -q 'the second thing' "$SANDBOX/text"
  grep -q '### Added' "$SANDBOX/text"
  grep -q 'a comment in a fence' "$SANDBOX/text"
  # Negative controls: not the section before it, nor the one whose number only starts the same.
  ! grep -q 'only starts like' "$SANDBOX/text"
  ! grep -q 'the first thing' "$SANDBOX/text"
  [ "$(cl web web-v1.0.0 | jq -r .text)" = '- the first thing' ]
}

@test "changelog: no section means the merged PRs between the tag and the release before it" {
  ship "first (#1)" web-v1.0.0
  ship "rc work (#2)" web-v1.1.0-rc1
  ship "late fix (#3)" web-v1.1.0
  ship "Merge branch main" web-v1.2.0
  run cl web web-v1.1.0
  assert_success
  [ "$(jq -r .source <<<"$output")" = "merged PRs" ]
  # A release compares against the release before it, not against its own candidate.
  [ "$(jq -r .prev <<<"$output")" = web-v1.0.0 ]
  [ "$(jq -r .range <<<"$output")" = web-v1.0.0..web-v1.1.0 ]
  [ "$(jq -r .text <<<"$output")" = "$(printf -- '- late fix (#3)\n- rc work (#2)')" ]
  # The candidate itself compares against what came before it.
  [ "$(cl web web-v1.1.0-rc1 | jq -r .prev)" = web-v1.0.0 ]
  # A merge commit and a subject with no PR number are not changes.
  [ "$(cl web web-v1.2.0 | jq -r .text)" = "" ]
}

@test "changelog: --json carries when the tag was made" {
  ship "first (#1)" web-v1.0.0
  [ "$(cl web | jq -r .at)" = "$(git -C "$CLONE" log -1 --format=%ct web-v1.0.0)" ]
}

# merged: the PRs on the remote branch in the last N days
# land <git commit args> - a commit that changes a file, so a path-limited log sees it.
land() { echo "$RANDOM" >> "$CLONE/log.txt"; git -C "$CLONE" add -A; git -C "$CLONE" commit -q "$@"; }

@test "merged: the PRs merged in the window on the fetched branch, newest first, and no merge commits" {
  old="$(date -d "30 days ago" +%s) +0000"; GIT_COMMITTER_DATE="$old" land -m "old work (#7)" --date="$old"
  land -m "fresh one (#8)"
  land -m "Merge branch x (#9)"
  land -m "fresh two (#10)"
  git -C "$CLONE" push -q origin main 2>/dev/null
  git -C "$CLONE" remote set-head origin main
  run "$RS" merged web
  assert_success
  [ "$output" = "$(printf "#10 fresh two\n#8 fresh one")" ]
  run "$RS" merged --days 60 web
  [ "$(wc -l <<<"$output")" = 3 ]
  # a commit that is not on the remote branch is not a merge
  land -m "local only (#11)"
  run "$RS" merged web
  refute_output --partial 'local only'
  run "$RS" merged --days soon web
  assert_failure
}

@test "merged: a clone whose origin has no HEAD, only master, reads origin/master" {
  # crypto-indexer and binks have no origin/HEAD; release-state read no branch there and died.
  land -m "on master (#12)"
  git -C "$CLONE" push -q origin main:master 2>/dev/null
  git -C "$CLONE" fetch -q origin
  git -C "$CLONE" symbolic-ref --delete refs/remotes/origin/HEAD 2>/dev/null || true
  git -C "$CLONE" update-ref -d refs/remotes/origin/main
  run "$RS" merged web
  assert_success
  assert_output '#12 on master'
}

@test "changelog: the first tag has no previous, and the default is the newest release" {
  ship "first (#1)" web-v1.0.0
  ship "next (#2)" web-v1.1.0
  ship "candidate (#3)" web-v1.2.0-rc1
  [ "$(cl web web-v1.0.0 | jq -r .prev)" = null ]
  run cl web
  assert_success
  [ "$(jq -r .tag <<<"$output")" = web-v1.1.0 ]
  # The picker lists every tag of the line, candidates too, newest first, and no sibling's.
  ship "sibling (#4)" other-v9.0.0
  [ "$(cl web | jq -c .tags)" = '["web-v1.2.0-rc1","web-v1.1.0","web-v1.0.0"]' ]
}

@test "changelog: only a tag of the project's line is read" {
  ship "first (#1)" web-v1.0.0
  ship "sibling (#2)" other-v9.0.0
  for bad in other-v9.0.0 main 'web-v1.0.0;id' 'web-v1.0.0 '; do
    run "$RS" changelog web "$bad"
    assert_failure 2
    assert_output --partial 'is not a release tag of web'
  done
  run "$RS" changelog web -rf
  assert_failure 2
  run "$RS" changelog lonely
  assert_failure 2
  assert_output --partial 'no checkout'
}

@test "changelog: text mode names the range and where it came from; --list names the tags" {
  ship "first (#1)" web-v1.0.0
  ship "second (#2)" web-v1.1.0
  run "$RS" changelog web
  assert_success
  assert_line --index 0 'web web-v1.1.0 (web-v1.0.0..web-v1.1.0, from merged PRs)'
  assert_line '- second (#2)'
  run "$RS" changelog --list web
  assert_output "$(printf 'web-v1.1.0\nweb-v1.0.0')"
}

@test "history: each project's tags newest first, with when, its commit and the release before it" {
  ship "first (#1)" web-v1.0.0
  ship "rc (#2)" web-v1.1.0-rc1
  ship "second (#3)" web-v1.1.0
  run "$RS" refresh web
  assert_success
  h() { jq -c ".releases.web$1" "$RELEASE_STATE_DIR/state.json"; }
  [ "$(h .line)" = '"release"' ]
  [ "$(h '.tags | map(.tag)')" = '["web-v1.1.0","web-v1.1.0-rc1","web-v1.0.0"]' ]
  # The same range the changelog reads: a release skips its own candidate.
  [ "$(h '.tags[0].prev')" = '"web-v1.0.0"' ]
  [ "$(h '.tags[2].prev')" = null ]
  [ "$(h '.tags[0].version')" = '"1.1.0"' ]
  [ "$(h '.tags[0].sha' | tr -d '"')" = "$(git -C "$CLONE" rev-parse web-v1.1.0^{commit})" ]
  [[ "$(h '.tags[0].at')" =~ ^[0-9]+$ ]]
  # Each tag names the PRs in its range, and the line names the repo the PR store keys them by.
  [ "$(h '.tags | map(.prs)')" = '[[3,2],[2],[1]]' ]
  git -C "$CLONE" remote set-url origin git@github.com:acme/infra.git
  "$RS" refresh web >/dev/null 2>&1
  [ "$(h .repo)" = '"acme/infra"' ]
  git -C "$CLONE" remote set-url origin https://git.example.com/acme/infra.git
  "$RS" refresh web >/dev/null 2>&1
  [ "$(h .repo)" = '"git.example.com/acme/infra"' ]
  git -C "$CLONE" remote set-url origin "$ORIGIN"
  # A subset refresh keeps the other projects' history.
  [ "$(jq -r '.releases | has("shop")' "$RELEASE_STATE_DIR/state.json")" = false ]
  "$RS" refresh >/dev/null 2>&1
  "$RS" refresh web >/dev/null 2>&1
  [ "$(jq -r '.releases | has("shop") and has("lonely")' "$RELEASE_STATE_DIR/state.json")" = true ]
}

@test "history: ahead counts the release branch's commits past the newest tag and names the lane's cut workflow" {
  ship "first (#1)" web-v1.0.0
  echo a >> "$CLONE/log.txt"; git -C "$CLONE" commit -qam "next (#2)"
  echo b >> "$CLONE/log.txt"; git -C "$CLONE" commit -qam "after (#3)"
  git -C "$CLONE" push -q origin main 2>/dev/null
  jq '.web = {cut_workflow: "cut-web.yml"}' "$RELEASE_CUT_CONF" > "$SANDBOX/c" && mv "$SANDBOX/c" "$RELEASE_CUT_CONF"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c --arg h "$(git -C "$CLONE" rev-parse HEAD)" '.releases.web.ahead | [.ref, .commits, .cut_workflow, .head == $h]' "$RELEASE_STATE_DIR/state.json")" '["origin/main",2,"cut-web.yml",true]'
  # A newest tag off the branch (a hotfix line) is an error, not the branch's whole history.
  git -C "$CLONE" checkout -q -b hotfix web-v1.0.0
  ship "hotfix (#4)" web-v1.0.1
  git -C "$CLONE" checkout -q main
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c '.releases.web.ahead | [.error, .commits]' "$RELEASE_STATE_DIR/state.json")" '["web-v1.0.1 is not on origin/main",null]'
  # Negative control: a release branch that cannot be fetched is an error, never a stale count.
  git -C "$CLONE" remote set-url origin "$SANDBOX/nowhere.git"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c '.releases.web.ahead | [.error, .commits]' "$RELEASE_STATE_DIR/state.json")" '["branch not fetched",null]'
}

@test "history and changelog: a project with no release tag reads its buildTags, and without them has none" {
  ship "build one (#1)" v0.5.0-web1
  ship "build two (#2)" v0.5.0-web2
  ship "sibling build (#3)" v0.5.0-other1
  # Negative control: per-build tags are not the release line, so with no buildTags there is none.
  run "$RS" refresh web
  assert_success
  [ "$(jq -r '.releases.web.line' "$RELEASE_STATE_DIR/state.json")" = none ]
  run "$RS" changelog web
  assert_failure 2
  assert_output --partial 'web has no release tags'
  jq '.trackers.web.buildTags = ["v*-web*"]' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh web
  assert_success
  [ "$(jq -c '.releases.web | [.line, .glob, (.tags | map(.tag)), .tags[0].prev]' "$RELEASE_STATE_DIR/state.json")" = '["build","v*-web*",["v0.5.0-web2","v0.5.0-web1"],"v0.5.0-web1"]' ]
  [ "$(cl web | jq -c '[.tag, .range, .text]')" = '["v0.5.0-web2","v0.5.0-web1..v0.5.0-web2","- build two (#2)"]' ]
  # buildTags never own the version: a game keeps waiting for its own release family.
  run bash -c ". '$PROJECT_NAME_LIB'; project_release_tag web"
  assert_output ''
}

# commit_tag <msg> <tag> <tagger> - a commit and an annotated tag in CLONE by that tagger.
commit_tag() {
  echo "$1" >> "$CLONE/log.txt"
  git -C "$CLONE" commit -qam "$1"
  git -C "$CLONE" -c user.name="$3" tag -a -m "$1" "$2"
}

@test "provenance: a tag is flow at the line start or by the cut workflow, legacy before, outside by hand after" {
  ship "old (#1)" web-v0.9.0
  ship "start (#2)" web-v1.0.0
  commit_tag "hand (#3)" web-v1.0.1 "Kenneth"
  commit_tag "cut (#4)" web-v1.1.0 cut.yml
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c '.releases.web | [.from, (.tags | map([.tag, .tagger, .provenance]))]' "$RELEASE_STATE_DIR/state.json")" \
    '["v1.0.0",[["web-v1.1.0","cut.yml","flow"],["web-v1.0.1","Kenneth","outside"],["web-v1.0.0",null,"flow"],["web-v0.9.0",null,"legacy"]]]'
  # Negative control: with no releaseFrom the whole line is legacy, the cut workflow's tag too.
  jq 'del(.trackers.web.releaseFrom)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  "$RS" refresh web >/dev/null
  assert_equal "$(jq -c '.releases.web | [.from, (.tags | map(.provenance) | unique)]' "$RELEASE_STATE_DIR/state.json")" '[null,["legacy"]]'
}

@test "provenance: a pin or image of a bare version is held to the line's own prefixed tag" {
  ship "start (#2)" web-v1.0.0
  commit_tag "cut (#4)" web-v1.1.0 cut.yml
  push_pin v1.1.0
  export KUBE_IMAGE=reg/web:v1.1.0
  run "$RS" refresh web
  assert_success
  assert_equal "$(row web-prod | jq -c '[.pinned.provenance, .live.provenance, .provenance]')" '["flow","flow","flow"]'
  # Negative control: the same lookup finds a hand tag's tagger, so its version is outside.
  commit_tag "hand (#5)" web-v1.2.0 "Kenneth"
  push_pin v1.2.0
  export KUBE_IMAGE=reg/web:v1.2.0
  run "$RS" refresh web
  assert_success
  assert_equal "$(row web-prod | jq -c '[.pinned.provenance, .provenance]')" '["outside","outside"]'
}

@test "provenance: an image that drops the v of a build tag outside the line is held to that tag" {
  ship "start (#2)" web-v1.0.0
  commit_tag "cut (#4)" v1.1.0-game1 cut.yml
  push_pin 1.1.0-game1
  export KUBE_IMAGE=reg/web:1.1.0-game1
  run "$RS" refresh web
  assert_success
  assert_equal "$(row web-prod | jq -c '[.status, .pinned.provenance, .live.provenance, .provenance]')" '["ok","flow","flow","flow"]'
  run "$RS" check
  refute_output --partial 'OUTSIDE web web-prod'
  # Negative control: the same bare value of a hand-cut build tag stays outside and pages.
  commit_tag "hand (#5)" v1.2.0-game1 "Kenneth"
  push_pin 1.2.0-game1
  export KUBE_IMAGE=reg/web:1.2.0-game1
  run "$RS" refresh web
  assert_success
  assert_equal "$(row web-prod | jq -c '[.pinned.provenance, .provenance]')" '["outside","outside"]'
  run "$RS" check
  assert_output --partial 'OUTSIDE web web-prod: pinned 1.2.0-game1 live 1.2.0-game1 was not released by the flow'
  # Negative control: a bare release value is never held to another product's root `v` tag.
  commit_tag "other (#6)" v1.3.0 cut.yml
  push_pin 1.3.0
  export KUBE_IMAGE=reg/web:1.3.0
  run "$RS" refresh web
  assert_success
  assert_equal "$(row web-prod | jq -c '[.pinned.provenance, .provenance]')" '["outside","outside"]'
}

@test "provenance: a started line with no cut workflow in the release-cut registry says so" {
  ship "start (#2)" web-v1.0.0
  export RELEASE_CUT_CONF="$SANDBOX/no-such.json"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -r '.releases.web.note' "$RELEASE_STATE_DIR/state.json")" "no cut_workflow for infra in $SANDBOX/no-such.json"
  # Negative control: with no releaseFrom there is no line to hold, so no note.
  jq 'del(.trackers.web.releaseFrom)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -r '.releases.web.note' "$RELEASE_STATE_DIR/state.json")" "null"
}

@test "provenance: refresh fetches the remote's tags, and says so when it cannot" {
  local tmp="$SANDBOX/cutter"
  git clone -q "$ORIGIN" "$tmp" 2>/dev/null
  git -C "$tmp" -c user.name=cut.yml -c user.email=c@c tag -a -m cut web-v1.2.0
  git -C "$tmp" push -q origin web-v1.2.0 2>/dev/null
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c '.releases.web | [.tags[0].tag, .tags[0].provenance, .note]' "$RELEASE_STATE_DIR/state.json")" '["web-v1.2.0","flow",null]'
  # Negative control: a remote that cannot be reached keeps the local tags and names it.
  git -C "$CLONE" remote set-url origin "$SANDBOX/nowhere.git"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -c '.releases.web | [.tags[0].tag, .note]' "$RELEASE_STATE_DIR/state.json")" '["web-v1.2.0","tags not fetched"]'
}

@test "provenance: a Deployment is flow only when the workflow's bot recorded a flow version" {
  jq '.trackers.shop.releaseFrom = "v1.0.0"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  git -C "$CODE" -c user.name=t -c user.email=t@t commit -q --allow-empty -m c
  git -C "$CODE" -c user.name=cut.yml -c user.email=t@t tag -a -m cut v1.1.0
  reply "$(node v1.1.0 SUCCESS 2026-11-06T10:00:00Z "" Kblack0610)" "$(node v1.1.0 SUCCESS 2026-11-05T10:00:00Z "" github-actions)" \
    "$(node v1.2.0 SUCCESS 2026-11-04T10:00:00Z "" github-actions)" "$(node v1.0.0 SUCCESS 2026-11-03T10:00:00Z "" 'github-actions[bot]')" \
    "$(node v0.9.0 SUCCESS 2026-11-02T10:00:00Z "" github-actions)"
  run "$RS" refresh shop
  assert_success
  local d; d="$(row shop-prod | jq -c .deploys)"
  # A hand back-fill of a flow version, a version no cut made, the start, and history before it.
  assert_equal "$(jq -c '.history | map(.provenance)' <<<"$d")" '["outside","flow","outside","flow","legacy"]'
  assert_equal "$(jq -c '.history[0].creator' <<<"$d")" '"Kblack0610"'
}

@test "provenance: a Deployment with no x.y.z is placed by its date, legacy before the line starts (ar-8480)" {
  jq '.trackers.shop.releaseFrom = "v1.0.0"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  git -C "$CODE" -c user.name=t -c user.email=t@t commit -q --allow-empty -m c
  # No tag to date the line by: a sha stays outside. Tags but no flow tag yet: the line has not
  # started, so it is legacy.
  run "$RS" provenance --dated shop abc1234 1795701600
  assert_equal "$(jq -r .provenance <<<"$output")" outside
  git -C "$CODE" -c user.name=Kenneth -c user.email=t@t tag -a -m hand shop-v1.0.1
  run "$RS" provenance --dated shop abc1234 1795701600
  assert_equal "$(jq -r .provenance <<<"$output")" legacy
  GIT_COMMITTER_DATE=2026-11-20T00:00:00Z git -C "$CODE" -c user.name=cut.yml -c user.email=t@t tag -a -m cut shop-v1.1.0
  # Before the line's oldest flow tag, a sha and `latest` are legacy; the same sha after it is outside.
  reply "$(node abc1234 SUCCESS 2026-11-21T10:00:00Z "" github-actions)" "$(node abc1234 FAILURE 2026-11-11T10:00:00Z "" github-actions)" \
    "$(node latest SUCCESS 2026-11-10T10:00:00Z "" github-actions)"
  run "$RS" refresh shop
  assert_success
  local d; d="$(row shop-prod | jq -c .deploys)"
  assert_equal "$(jq -c '.history | map(.provenance)' <<<"$d")" '["outside","legacy","legacy"]'
  assert_equal "$(jq '[.. | objects | select(has("recorded"))] | length' <<<"$d")" 0
  # The door release-legacy-archive reads: <value> <epoch> pairs, the same rule.
  run "$RS" provenance --dated shop abc1234 1794830400 abc1234 1795701600 1.2.0 1794830400
  assert_success
  assert_equal "$(jq -sc 'map(.provenance)' <<<"$output")" '["legacy","outside","outside"]'
}

@test "provenance: a store channel is flow only while it serves the workflow's own upload" {
  store_setup
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z "" github-actions)"
  run "$RS" refresh game
  assert_success
  assert_equal "$(row game-steam-beta | jq -c '[.status, .pinned.provenance, .live.provenance, .provenance]')" '["ok","flow","flow","flow"]'
  # Negative control: the same upload recorded by a person is outside, and so is what it serves.
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z "" Kblack0610)"
  run "$RS" refresh game
  assert_success
  assert_equal "$(row game-steam-beta | jq -c '[.status, .pinned.provenance, .live.provenance, .provenance]')" '["ok","outside","outside","outside"]'
}

@test "provenance: check pages a channel a person moved, and a flow one stays quiet" {
  store_setup
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z "" github-actions)"
  "$RS" refresh game >/dev/null
  run "$RS" check
  refute_output --partial 'OUTSIDE game game-steam-beta'
  # Negative control: the same upload recorded by a person is outside, and check names it.
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z "" Kblack0610)"
  "$RS" refresh game >/dev/null
  run "$RS" check
  assert_failure
  assert_output --partial 'OUTSIDE game game-steam-beta: pinned v0.5.0-g1 live v0.5.0-g1 was not released by the flow'
  # A pin that names no version (a sha, latest) is no release by hand, so it pages nothing.
  jq '.rows |= map(if .id == "game-steam-beta" then .pinned.value = "latest" else . end)' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s"
  mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  run "$RS" check
  refute_output --partial 'OUTSIDE game game-steam-beta'
}

@test "provenance: check pages a hand tag until a flow tag follows it" {
  ship "start (#1)" web-v1.0.0
  commit_tag "hand (#2)" web-v1.0.1 "Kenneth"
  "$RS" refresh web >/dev/null
  run "$RS" check
  assert_failure
  assert_output --partial 'OUTSIDE web tag web-v1.0.1: tagged by Kenneth, not by the cut workflow'
  # The implicit release row pins this tag, so the tag line is the one page for it.
  assert_equal "$(grep -c '^OUTSIDE web ' <<<"$output")" 1
  # A flow cut after it makes the hand tag history: still outside, no longer paged.
  commit_tag "cut (#3)" web-v1.1.0 cut.yml
  "$RS" refresh web >/dev/null
  assert_equal "$(jq -c '.releases.web.tags | map(.provenance)' "$RELEASE_STATE_DIR/state.json")" '["flow","outside","flow"]'
  run "$RS" check
  refute_output --partial 'web-v1.0.1'
}

@test "provenance: check skips a drift legacy on both sides, and names one whose pin is on the line" {
  push_pin v0.8.0
  export KUBE_IMAGE=reg/web:v0.9.0
  "$RS" refresh >/dev/null
  jq '.rows |= map(if .drift_since then .drift_since -= 120 else . end)' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s"
  mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  assert_equal "$(field web-prod '[.status, .pinned.provenance, .live.provenance, .provenance] | join(" ")')" 'drift legacy legacy legacy'
  run "$RS" check --grace 1
  # web-prod is legacy on both sides, so it asks nothing; web-preview's pin is a sha, which a
  # started line cannot place, so that drift still pages.
  assert_failure
  refute_output --partial 'web-prod'
  assert_output --partial 'DRIFT web web-preview: pinned pre-abc'
  # Negative control: the line starts at the pin, so the same drift is on the line and pages.
  jq '.trackers.web.releaseFrom = "v0.8.0"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  "$RS" refresh >/dev/null
  jq '.rows |= map(if .drift_since then .drift_since -= 120 else . end)' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s"
  mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  assert_equal "$(field web-prod .provenance)" outside
  run "$RS" check --grace 1
  assert_failure
  assert_output --partial 'DRIFT web web-prod: pinned v0.8.0 live v0.9.0'
}

@test "project_tag_scope: a repo's own tagGlob loses a sibling's buildTags, so a build sits in one history" {
  ship "release (#1)" v1.0.0
  ship "game build (#2)" v0.5.0-web1
  jq '.trackers.infra.tagGlob = "v*"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  tags() { bash -c ". '$PROJECT_NAME_LIB'; project_tag_scope infra && printf '%s|' \"\$_PTS_GLOB\" && git_tags \"\$_PTS_REPO\" infra \"\$_PTS_SCOPED\" \"\$_PTS_GLOB\" | paste -sd,"; }
  # Negative control: with no sibling claiming it, the repo's v* lists the build.
  run tags
  assert_output 'v*|v1.0.0,v0.5.0-web1'
  jq '.trackers.web.buildTags = ["v*-web*"]' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run tags
  assert_output 'v* !v*-web*|v1.0.0'
  run "$RS" refresh
  assert_success
  [ "$(jq -c '.releases.web.tags | map(.tag)' "$RELEASE_STATE_DIR/state.json")" = '["v0.5.0-web1"]' ]
}

@test "history: several build families read newest first by date, not by name" {
  # By version sort shapecity3 > barrage9 at the same base; by date barrage9 is the newest.
  GIT_COMMITTER_DATE=@1700000000 ship "game build (#1)" v0.5.0-shapecity3
  GIT_COMMITTER_DATE=@1700000100 ship "barrage build (#2)" v0.5.0-barrage9
  jq '.trackers.web.buildTags = ["v*-shapecity*", "v*-barrage*"]' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh web
  assert_success
  [ "$(jq -c '.releases.web.tags | map(.tag)' "$RELEASE_STATE_DIR/state.json")" = '["v0.5.0-barrage9","v0.5.0-shapecity3"]' ]
}

@test "pinned: a gitops pin says when the file took its value and the value before it" {
  run "$RS" refresh web
  # The first pin has no value before it.
  [ "$(field web-prod '.pinned | [.value, .prev] | @json')" = '["v1.0.0",null]' ]
  [ "$(field web-prod .pinned.at)" = "$(git -C "$CLONE" log -1 --format=%ct)" ]
  push_pin v1.1.0
  run "$RS" refresh web
  assert_success
  [ "$(field web-prod '.pinned | [.value, .prev] | @json')" = '["v1.1.0","v1.0.0"]' ]
  [ "$(field web-prod .pinned.at)" = "$(git -C "$SANDBOX/pusher" log -1 --format=%ct)" ]
  # A later commit that only moves another line holding the same string is not when the pin moved.
  set_at="$(git -C "$SANDBOX/pusher" log -1 --format=%ct)"
  printf 'spec:\n  values:\n    image:\n      tag: v1.1.0\n    sidecar: v1.1.0\n' > "$SANDBOX/pusher/apps/web/helmrelease.yaml"
  GIT_COMMITTER_DATE=@2000000000 git -C "$SANDBOX/pusher" commit -qam sidecar
  sed -i 's/sidecar: v1.1.0/sidecar: v1.2.0/' "$SANDBOX/pusher/apps/web/helmrelease.yaml"
  GIT_COMMITTER_DATE=@2000000100 git -C "$SANDBOX/pusher" commit -qam 'sidecar bump'
  git -C "$SANDBOX/pusher" push -q origin main 2>/dev/null
  run "$RS" refresh web
  assert_success
  [ "$(field web-prod '.pinned | [.value, .prev, .at] | @json')" = "[\"v1.1.0\",\"v1.0.0\",$set_at]" ]
  # The kustomize pin reads its own history the same way.
  [ "$(field web-preview '.pinned | [.value, .prev] | @json')" = '["pre-abc",null]' ]
}

@test "pinned: a submodule path pins the commit its gitlink records, with when and the one before" {
  # A tool deployed as a dotfiles submodule: git show fails on a gitlink with "bad object".
  local tmp="$SANDBOX/pusher" a=1111111111111111111111111111111111111111 b=2222222222222222222222222222222222222222
  rm -rf "$tmp"; git clone -q "$ORIGIN" "$tmp" 2>/dev/null
  git -C "$tmp" config user.email t@t; git -C "$tmp" config user.name t
  git -C "$tmp" update-index --add --cacheinfo "160000,$a,.local/src/gungan"
  GIT_COMMITTER_DATE=@1700000000 git -C "$tmp" commit -qm 'add gungan'
  echo note > "$tmp/notes.txt"; git -C "$tmp" add notes.txt; git -C "$tmp" commit -qm unrelated
  git -C "$tmp" push -q origin main 2>/dev/null
  jq '.trackers.shop.targets += [{"id": "gungan", "channel": "prod", "pinned": {"repo": "infra", "path": ".local/src/gungan"}}]' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh shop
  assert_success
  assert_equal "$(git -C "$CLONE" ls-tree origin/main .local/src/gungan | cut -c1-6)" 160000
  assert_equal "$(field gungan '.pinned | [.value, .prev, .at, .error] | @json')" "[\"$a\",null,1700000000,null]"
  git -C "$tmp" update-index --cacheinfo "160000,$b,.local/src/gungan"
  GIT_COMMITTER_DATE=@1700000100 git -C "$tmp" commit -qm 'bump gungan'
  git -C "$tmp" push -q origin main 2>/dev/null
  run "$RS" refresh shop
  assert_success
  assert_equal "$(field gungan '.pinned | [.value, .prev, .at] | @json')" "[\"$b\",\"$a\",1700000100]"
  assert_equal "$(field gungan .pinned.value)" "$(git -C "$CLONE" ls-tree origin/main .local/src/gungan | awk '{print $3}')"
}

@test "released: each commit's first tag on the line, none yet as null, an unknown commit as an error" {
  ship "first (#1)" web-v1.0.0
  ship "second (#2)" other-v9.0.0
  b=$(git -C "$CLONE" rev-parse HEAD)
  ship "third (#3)" web-v1.1.0
  echo more >> "$CLONE/log.txt"; git -C "$CLONE" commit -qam "fourth (#4)"
  d=$(git -C "$CLONE" rev-parse HEAD)
  at=$(git -C "$CLONE" log -1 --format=%ct web-v1.1.0)
  # one walk places them all: a short sha reads as its commit, and a repeat answers again
  run "$RS" released web "$b" "$d" 0123456789abcdef '--all' "${b:0:10}" "$d"
  assert_success
  assert_line --index 0 "{\"sha\":\"$b\",\"tag\":\"web-v1.1.0\",\"at\":$at}"
  assert_line --index 1 "{\"sha\":\"$d\",\"tag\":null,\"at\":null}"
  assert_line --index 2 '{"sha":"0123456789abcdef","tag":null,"at":null,"error":"commit not in the checkout"}'
  assert_line --index 3 '{"sha":"--all","tag":null,"at":null,"error":"not a commit sha"}'
  assert_line --index 4 "{\"sha\":\"${b:0:10}\",\"tag\":\"web-v1.1.0\",\"at\":$at}"
  assert_line --index 5 "{\"sha\":\"$d\",\"tag\":null,\"at\":null}"
  run "$RS" released lonely "$b"
  assert_failure 2
  assert_output --partial 'no checkout'
}

@test "released: one git process a tag, never one a commit, however many shas it is given" {
  # Each sha ran its own cat-file and `tag --contains`: 605 merges took minutes of a fleet-bench
  # chain count and held the Sentinel pass past every recheck's wait (2026-11-30).
  local shas=() i real
  for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
    echo "$i" >> "$CLONE/log.txt"; git -C "$CLONE" add -A; GIT_COMMITTER_DATE="@$((1700000000 + i * 100)) +0000" git -C "$CLONE" commit -qm "c$i (#$i)"; shas+=("$(git -C "$CLONE" rev-parse HEAD)")
    [ $((i % 4)) -ne 0 ] || git -C "$CLONE" tag "web-v1.$i.0"
  done
  real=$(command -v git)
  mkdir -p "$SANDBOX/gitlog"
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s/gitlog/calls"\nexec "%s" "$@"\n' "$SANDBOX" "$real" > "$SANDBOX/gitlog/git"
  chmod +x "$SANDBOX/gitlog/git"
  PATH="$SANDBOX/gitlog:$PATH" run "$RS" released web "${shas[@]}"
  assert_success
  assert_equal "$(grep -c '"tag":"web-v1.4.0"' <<<"$output")" 4
  assert_equal "$(grep -c '"tag":null' <<<"$output")" 0
  refute_line --partial '"error"'
  # three tags walked, so a handful of calls for twelve shas, and no per-commit lookup
  run grep -c -- '--contains' "$SANDBOX/gitlog/calls"
  assert_output 0
  [ "$(wc -l < "$SANDBOX/gitlog/calls")" -lt 12 ] || fail "$(cat "$SANDBOX/gitlog/calls")"
}

@test "released: a commit a partial clone lacks is an error read locally, never fetched from its promisor remote" {
  ship "first (#1)" web-v1.0.0
  b=$(git -C "$CLONE" rev-parse HEAD)
  printf '#!/bin/sh\ntouch "%s/fetched"\nexit 1\n' "$SANDBOX" > "$SANDBOX/fake-upload-pack"; chmod +x "$SANDBOX/fake-upload-pack"
  git -C "$CLONE" config core.repositoryformatversion 1
  git -C "$CLONE" config extensions.partialClone origin
  git -C "$CLONE" config remote.origin.promisor true
  git -C "$CLONE" config remote.origin.uploadpack "'$SANDBOX/fake-upload-pack'"
  run "$RS" released web "$b" 0123456789abcdef0123456789abcdef01234567
  assert_success
  assert_line --index 0 "{\"sha\":\"$b\",\"tag\":\"web-v1.0.0\",\"at\":$(git -C "$CLONE" log -1 --format=%ct web-v1.0.0)}"
  assert_line --index 1 '{"sha":"0123456789abcdef0123456789abcdef01234567","tag":null,"at":null,"error":"commit not in the checkout"}'
  [ ! -e "$SANDBOX/fetched" ] || fail "released fetched a missing commit from the promisor remote"
  # NEGATIVE CONTROL: the same lookup with lazy fetch on reaches the remote.
  git -C "$CLONE" cat-file -e 0123456789abcdef0123456789abcdef01234567^{commit} 2>/dev/null || true
  [ -e "$SANDBOX/fetched" ] || fail "the fake promisor remote was never reached, so the check above proves nothing"
}

@test "changelog: a heading that only starts with the version is not its section" {
  printf '## [1.1.01] - 2026-01-15\n\n- another release\n' > "$CLONE/CHANGELOG.md"
  ship "first (#1)" web-v1.0.0
  ship "second (#2)" web-v1.1.0
  run cl web web-v1.1.0
  [ "$(jq -r .source <<<"$output")" = "merged PRs" ]
}

@test "changelog: a release is listed above its own candidates" {
  ship "first (#1)" web-v1.0.0
  ship "candidate (#2)" web-v1.1.0-rc1
  ship "release (#3)" web-v1.1.0
  [ "$(cl web | jq -c .tags)" = '["web-v1.1.0","web-v1.1.0-rc1","web-v1.0.0"]' ]
}

@test "changelog: more merged PRs than the cap end with a line saying so" {
  ship "first (#1)" web-v1.0.0
  for i in $(seq 1 103); do ship "change $i (#$((i + 1)))" "wip-$i"; git -C "$CLONE" tag -d "wip-$i" >/dev/null; done
  git -C "$CLONE" tag web-v1.1.0
  run cl web web-v1.1.0
  assert_success
  [ "$(jq -r .text <<<"$output" | wc -l)" -eq 101 ]
  [ "$(jq -r .text <<<"$output" | tail -1)" = '- ... and older PRs, not shown' ]
}

@test "changelog: a product with a folder of its own does not take the repo root's changelog" {
  jq '.trackers.web.path = "apps/web"' "$PROJECT_MAP_FILE" > "$SANDBOX/map" && mv "$SANDBOX/map" "$PROJECT_MAP_FILE"
  printf '## 1.1.0\n\n- the other product\n' > "$CLONE/CHANGELOG.md"
  ship "first (#1)" web-v1.0.0
  ship "second (#2)" web-v1.1.0
  [ "$(cl web web-v1.1.0 | jq -r .source)" = "merged PRs" ]
  mkdir -p "$CLONE/apps/web"; printf '## 1.1.0\n\n- the web product\n' > "$CLONE/apps/web/CHANGELOG.md"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm "web log"; git -C "$CLONE" tag -f web-v1.1.0 >/dev/null
  [ "$(cl web web-v1.1.0 | jq -r .text)" = "- the web product" ]
}

@test "changelog: a product in a monorepo lists its own PRs, then the repo's others counted" {
  jq '.trackers.web.path = "apps/web"' "$PROJECT_MAP_FILE" > "$SANDBOX/map" && mv "$SANDBOX/map" "$PROJECT_MAP_FILE"
  ship "first (#1)" web-v1.0.0
  # Only engine work between two tags: none under the folder, so it says so and lists the rest.
  ship "engine fix (#2)" wip-a; git -C "$CLONE" tag -d wip-a >/dev/null
  ship "ci change (#3)" web-v1.1.0
  [ "$(cl web web-v1.1.0 | jq -r .text)" = "$(printf -- 'No merged PR touches apps/web. 2 merged PRs elsewhere in the repo, touching nothing under apps/web:\n\n- ci change (#3)\n- engine fix (#2)')" ]
  # Its own PR first, then the one elsewhere, counted once.
  mkdir -p "$CLONE/apps/web"; echo x > "$CLONE/apps/web/f"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm "web feature (#4)"
  ship "engine again (#5)" web-v1.2.0
  [ "$(cl web web-v1.2.0 | jq -r .text)" = "$(printf -- '- web feature (#4)\n\n1 merged PR elsewhere in the repo, touching nothing under apps/web:\n\n- engine again (#5)')" ]
  # Negative control: a project that is its whole repo has no elsewhere.
  jq 'del(.trackers.web.path)' "$PROJECT_MAP_FILE" > "$SANDBOX/map" && mv "$SANDBOX/map" "$PROJECT_MAP_FILE"
  [ "$(cl web web-v1.2.0 | jq -r .text)" = "$(printf -- '- engine again (#5)\n- web feature (#4)')" ]
}

# node <version> <state> <at> [build] - one Deployment as the GraphQL answer carries it; a build
# goes in the payload, which GraphQL returns JSON-encoded twice (a string holding a JSON string),
# as platform's pmp-android-prod answered on 2026-11-19.
node() {
  local payload='""' creator=null
  [ -z "${4:-}" ] || payload="$(jq -nc --arg b "$4" '{build: $b} | tojson | tojson')"
  [ -z "${5:-}" ] || creator="{\"login\":\"$5\"}"
  printf '{"createdAt":"%s","description":"%s","commitOid":"abcdef1234","payload":%s,"ref":{"name":"main"},"creator":%s,"latestStatus":{"state":"%s","logUrl":"https://example.test/run/%s","createdAt":"%s"}}' "$3" "$1" "$payload" "$creator" "$2" "$1" "$3"
}
reply() { local IFS=,; GH_REPLY="{\"data\":{\"repository\":{\"deployments\":{\"nodes\":[$*]}}}}"; export GH_REPLY; }

@test "doctor 4c accepts the store kinds and names one missing a field" {
  cat > "$PROJECT_MAP_FILE" <<EOF
{
  "paths": { "$CODE": "code" },
  "trackers": {
    "game": { "repo": "code", "targets": [
      {"id": "a-steam-beta", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1", "branch": "beta"}}},
      {"id": "a-play-internal", "channel": "internal", "pinned": {"deployed": true}, "live": {"play": {"package": "p", "track": "internal"}}},
      {"id": "a-testflight", "channel": "beta", "pinned": {"deployed": true}, "live": {"testflight": {"app": "2"}}},
      {"id": "b-steam-beta", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1"}}},
      {"id": "c-two-kinds", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "1", "branch": "beta"}, "testflight": {"app": "2"}}}
    ]}
  }
}
EOF
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_output --partial 'target "b-steam-beta": live needs'
  assert_output --partial 'target "c-two-kinds": live names more than one kind'
  refute_output --partial 'target "a-'
}

@test "doctor 4c: channel words come from the registry channels map, each a stage at or above alpha" {
  notes_stub '[]'
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  refute_output --partial 'channels'
  # A rung below alpha, or one not on the ladder, is named.
  jq '.channels.preview = "dev" | .channels.edge = "staging"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_failure
  assert_output --partial 'channels.preview: "dev" is not a stage at or above alpha (draft|dev|alpha|beta|prod)'
  assert_output --partial 'channels.edge: "staging" is not a stage at or above alpha'
  # With no map, a registry with targets fails once, not once per target.
  jq 'del(.channels)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_failure
  assert_output --partial 'registry has no channels map'
  refute_output --partial 'is not one of'
}

@test "doctor 4c names a buildTags that is not a list of single globs" {
  jq '.trackers.web.buildTags = ["v*-web*"] | .trackers.shop.buildTags = ["v*-a v*-b", ""] | .trackers.lonely.buildTags = "v*"' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_output --partial 'trackers.shop.buildTags has "v*-a v*-b": each entry is one glob'
  assert_output --partial 'trackers.shop.buildTags has "":'
  assert_output --partial 'trackers.lonely.buildTags is not a list of globs'
  refute_output --partial 'trackers.web.buildTags'
}

@test "doctor names a releaseFrom that is not a bare vX.Y.Z" {
  jq '.trackers.shop.releaseFrom = "1.0.0" | .trackers.lonely.releaseFrom = 5' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_output --partial 'trackers.shop.releaseFrom is "1.0.0": give the version the line starts at'
  assert_output --partial 'trackers.lonely.releaseFrom is 5:'
  # Negative control: web's v1.0.0 is a line start.
  refute_output --partial 'trackers.web.releaseFrom'
}

@test "deploys: the target id names the environment in the project's github repo" {
  run "$RS" refresh shop
  assert_success
  run grep -c '^api graphql' "$SANDBOX/gh.calls"
  assert_output 1
  run cat "$SANDBOX/gh.calls"
  assert_output --partial "-f owner=acme -f name=code -f env=shop-prod -F n=10"
  assert_equal "$(row shop-prod | jq -c '.deploys | [.source, .history, .prev, .last, .error]')" '["acme/code",[],null,null,null]'
}

@test "deploys: last is the newest finished, prev the version before the newest success" {
  reply "$(node v4 PENDING 2026-11-05T10:00:00Z)" "$(node v3 FAILURE 2026-11-04T10:00:00Z)" \
    "$(node v2 SUCCESS 2026-11-03T10:00:00Z)" "$(node v2 SUCCESS 2026-11-02T10:00:00Z)" "$(node v1 SUCCESS 2026-11-01T10:00:00Z)"
  "$RS" refresh shop
  local d; d="$(row shop-prod | jq -c .deploys)"
  assert_equal "$(jq -r '.last.version + " " + .last.state' <<<"$d")" "v3 fail"
  assert_equal "$(jq -r '.prev' <<<"$d")" "v1"
  assert_equal "$(jq -r '.history | length' <<<"$d")" 5
  assert_equal "$(jq -r '.history[0].state' <<<"$d")" "pending"
  assert_equal "$(jq -r '.last.url' <<<"$d")" "https://example.test/run/v3"
}

@test "deploys: a rollback's prev is the version it replaced" {
  reply "$(node v1 SUCCESS 2026-11-03T10:00:00Z)" "$(node v2 SUCCESS 2026-11-02T10:00:00Z)" "$(node v1 SUCCESS 2026-11-01T10:00:00Z)"
  "$RS" refresh shop
  assert_equal "$(row shop-prod | jq -r .deploys.prev)" "v2"
}

@test "deploys: a deployment with no description falls back to its ref" {
  reply '{"createdAt":"2026-11-01T10:00:00Z","description":"","commitOid":"abcdef1234","ref":{"name":"release-1"},"latestStatus":{"state":"SUCCESS","logUrl":"","createdAt":"2026-11-01T10:00:00Z"}}'
  "$RS" refresh shop
  assert_equal "$(row shop-prod | jq -c '.deploys.last | [.version, .url]')" '["release-1",null]'
}

@test "deploys: a failed call says so and keeps no earlier history" {
  reply "$(node v2 SUCCESS 2026-11-02T10:00:00Z)"
  "$RS" refresh shop
  GH_FAIL=1 run "$RS" refresh shop
  assert_success
  assert_equal "$(row shop-prod | jq -c '.deploys | [.error, .history, .prev, .last]')" '["gh api failed",[],null,null]'
  run "$RS" show shop
  assert_line --regexp '^shop .* not read +not read +none declared$'
}

@test "deploys: an unreadable answer is an error, not an empty history" {
  GH_REPLY='{"errors":"no data"}' "$RS" refresh shop
  assert_equal "$(row shop-prod | jq -r .deploys.error)" "unreadable answer"
}

@test "deploys: a repo not on github and an implicit row make no call" {
  run "$RS" refresh web lonely
  assert_success
  [ ! -e "$SANDBOX/gh.calls" ]
  assert_equal "$(row web-prod | jq -r .deploys.source)" "none"
  assert_equal "$(row lonely | jq -r .deploys.source)" "none"
}

@test "deploys: show prints PREV and LAST DEPLOY" {
  reply "$(node v2 FAILURE 2026-11-03T10:00:00Z)" "$(node v2 SUCCESS 2026-11-02T10:00:00Z)" "$(node v1 SUCCESS 2026-11-01T10:00:00Z)"
  "$RS" refresh shop
  run env TZ=UTC "$RS" show shop
  assert_success
  assert_line --index 1 --partial "PREV"
  assert_line --index 1 --partial "LAST DEPLOY"
  assert_line --regexp '^shop .* v1 +11-03 10:00 fail'
}

# --- store channels. rbw and curl are the store stubs (helpers/store.bash); the curl stub's replies
# here are the env vars below, printed the way store_get reads them.

store_setup() {
  store_stubs <<'ROUTE'
case "$url" in
  *GetAppBetas*) printf '%s' "${STEAM_BETAS:-}" ;;
  *GetAppBuilds*) [ "${STEAM_BUILDS_FAIL:-0}" = 1 ] && exit 22; printf '%s' "${STEAM_BUILDS_REPLY:-}" ;;
  */tracks/*/releases*) printf '%s' "${PLAY_REPLY:-}" ;;
  *appstoreconnect*) printf '%s' "${ASC_REPLY:-}" ;;
esac
ROUTE
  printf 'steam-secret-key\n' > "$SANDBOX/rbw/release_state_steam"
  cat > "$PROJECT_MAP_FILE" <<EOF
{
  "paths": { "$CODE": "code", "$CLONE": "infra" },
  "trackers": {
    "infra": { "system": "none" },
    "web": { "repo": "infra", "type": "app", "releaseFrom": "v1.0.0", "targets": [
      {"id": "web-prod", "channel": "prod", "pinned": {"repo": "infra", "branch": "main", "path": "apps/web/helmrelease.yaml"}, "live": {"k8s": {"context": "c", "namespace": "n", "deployment": "web"}}}
    ]},
    "game": { "repo": "code", "releaseFrom": "v0.5.0", "targets": [
      {"id": "game-steam-beta", "channel": "beta", "pinned": {"deployed": true}, "live": {"steam": {"app": "111", "branch": "beta"}}},
      {"id": "game-play-internal", "channel": "internal", "pinned": {"deployed": true}, "live": {"play": {"package": "com.acme.game", "track": "internal"}}},
      {"id": "game-testflight", "channel": "beta", "pinned": {"deployed": true}, "live": {"testflight": {"app": "222"}}}
    ]}
  }
}
EOF
  export STEAM_BETAS='{"response":{"result":1,"betas":{"beta":{"BuildID":4230881,"Description":"","ReqPassword":false}}}}'
  export STEAM_BUILDS_REPLY='{"response":{"result":1,"builds":{"4230881":{"BuildID":4230881,"Description":"game v0.5.0-g1 abcdef123456"}}}}'
  export PLAY_REPLY='{"releases":[
    {"releaseName":"v0.4.0-g9","track":"internal","activeArtifacts":[{"versionCode":90}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED"},
    {"releaseName":"v0.5.0-g1","track":"internal","activeArtifacts":[{"versionCode":101}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED"},
    {"releaseName":"v0.6.0-draft","track":"internal","activeArtifacts":[{"versionCode":200}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_DRAFT"}]}'
  export ASC_REPLY='{"data":[{"type":"builds","id":"b1","attributes":{"version":"4321"}}],"included":[{"type":"preReleaseVersions","id":"p1","attributes":{"version":"0.5.0"}}]}'
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z)"
}

play_key() { store_play_key release_state_play; }

asc_key() { store_asc_key release_state_asc; }

# unb64url <text> -> the decoded bytes of one JWT segment.
unb64url() { local s="${1//-/+}"; s="${s//_//}"; while [ $(( ${#s} % 4 )) -ne 0 ]; do s="$s="; done; printf '%s' "$s" | base64 -d; }

@test "steam: live is the tag in the branch's build description, and it matches the recorded upload" {
  store_setup
  run "$RS" refresh game
  assert_success
  assert_equal "$(row game-steam-beta | jq -c '[.pinned.value, .live.value, .live.build, .status]')" '["v0.5.0-g1","v0.5.0-g1","4230881","ok"]'
}

@test "steam: a branch on another build than the last upload is drift" {
  store_setup
  reply "$(node v0.6.0-g2 SUCCESS 2026-11-03T10:00:00Z)" "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z)"
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.pinned.value, .live.value, .status]')" '["v0.6.0-g2","v0.5.0-g1","drift"]'
}

@test "steam: a failed upload does not move the pin" {
  store_setup
  reply "$(node v0.6.0-g2 FAILURE 2026-11-03T10:00:00Z)" "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z)"
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -r .status)" ok
}

@test "steam: a build with no tag in its description shows its BuildID" {
  store_setup
  export STEAM_BUILDS_REPLY='{"response":{"builds":{"4230881":{"Description":"manual upload"}}}}'
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -r .live.value)" 4230881
}

@test "steam: a failed build list is unknown, not a BuildID that reads as drift" {
  store_setup
  STEAM_BUILDS_FAIL=1 "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.live.value, .live.error, .status]')" '[null,"steam GetAppBuilds failed","unknown"]'
}

@test "steam: a build outside the listed window is unknown" {
  store_setup
  export STEAM_BUILDS_REPLY='{"response":{"builds":{"999":{"Description":"game v0.1.0 abc"}}}}'
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.live.error, .status]')" '["build 4230881 is not in the last 50 builds","unknown"]'
}

@test "play: version codes sent as strings compare as numbers" {
  store_setup
  play_key
  export PLAY_REPLY='{"releases":[
    {"releaseName":"v0.4.0-g9","activeArtifacts":[{"versionCode":"9999"}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED"},
    {"releaseName":"v0.5.0-g1","activeArtifacts":[{"versionCode":"10000"}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED"}]}'
  "$RS" refresh game
  assert_equal "$(row game-play-internal | jq -c '[.live.value, .live.build]')" '["v0.5.0-g1","10000"]'
}

@test "play: a published release with no name says so" {
  store_setup
  play_key
  export PLAY_REPLY='{"releases":[{"activeArtifacts":[{"versionCode":7}],"releaseLifecycleState":"RELEASE_LIFECYCLE_STATE_PUBLISHED"}]}'
  "$RS" refresh game
  assert_equal "$(row game-play-internal | jq -r .live.error)" "published release has no name"
}

@test "steam: a branch the app does not have says so" {
  store_setup
  export STEAM_BETAS='{"response":{"betas":{}}}'
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.live.error, .status]')" '["no branch beta on the app","unknown"]'
}

@test "store: a channel with no recorded upload is released, with live shown and the pin not recorded" {
  store_setup
  unset GH_REPLY
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.pinned.value, .live.value, .status]')" '[null,"v0.5.0-g1","released"]'
  run "$RS" show game
  assert_line --regexp '^game +beta game-steam-beta +not recorded +v0\.5\.0-g1 +released'
}

@test "store: unreadable deploy history is unknown, never the store's value called matching" {
  store_setup
  GH_FAIL=1 "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.pinned.error, .status]')" '["deploy history unreadable","unknown"]'
}

@test "store: a credential reaches curl on stdin and never on its command line" {
  store_setup
  play_key
  "$RS" refresh game
  grep -q 'steam-secret-key' "$SANDBOX/curl.config"
  grep -q 'Bearer play-token' "$SANDBOX/curl.config"
  run grep -E 'steam-secret-key|play-token|assertion' "$SANDBOX/curl.argv"
  assert_failure
  run grep -E 'steam-secret-key|play-token|PRIVATE KEY' "$RELEASE_STATE_DIR/state.json"
  assert_failure
}

@test "store: a locked vault never calls rbw get, and each row says why" {
  store_setup
  : > "$SANDBOX/rbw/locked"
  run "$RS" refresh game
  assert_success
  run grep -c '^rbw get' "$SANDBOX/rbw/calls.log"
  assert_output 0
  assert_equal "$(row game-steam-beta | jq -c '[.live.error, .status]')" '["rbw is locked","unknown"]'
  assert_equal "$(row game-testflight | jq -r .live.error)" "rbw is locked"
}

@test "store: a missing entry is unknown and names the entry, the other stores still read" {
  store_setup
  play_key
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -c '[.live.error, .status]')" '["no rbw entry release_state_asc","unknown"]'
  assert_equal "$(row game-play-internal | jq -r .status)" ok
}

@test "store: a refresh with no store target never touches rbw" {
  store_setup
  export KUBE_IMAGE=reg/web:v1.0.0
  run "$RS" refresh web
  assert_success
  [ ! -e "$SANDBOX/rbw/calls.log" ]
}

@test "store: an api failure is unknown" {
  store_setup
  play_key
  asc_key
  CURL_FAIL=1 "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -r .live.error)" "steam GetAppBetas failed"
  assert_equal "$(row game-play-internal | jq -r .live.error)" "google token request failed"
  assert_equal "$(row game-testflight | jq -r .live.error)" "app store connect request failed"
}

@test "play: live is the highest published release, a draft does not count" {
  store_setup
  play_key
  "$RS" refresh game
  assert_equal "$(row game-play-internal | jq -c '[.live.value, .live.build, .status]')" '["v0.5.0-g1","101","ok"]'
}

@test "play: reads the edit-free release list, and opens no edit" {
  store_setup
  play_key
  "$RS" refresh game
  grep -q '/applications/com.acme.game/tracks/internal/releases"' "$SANDBOX/curl.config"
  run grep '/edits' "$SANDBOX/curl.config"
  assert_failure
}

@test "play: the token request is a service-account JWT that verifies against the key" {
  store_setup
  play_key
  "$RS" refresh game
  local jwt h c s
  jwt="$(grep -o 'assertion=[^"]*' "$SANDBOX/curl.config" | cut -d= -f2)"
  IFS=. read -r h c s <<<"$jwt"
  assert_equal "$(unb64url "$c" | jq -c '[.iss, .scope]')" '["reader@acme.iam","https://www.googleapis.com/auth/androidpublisher"]'
  openssl pkey -in "$SANDBOX/play.pem" -pubout -out "$SANDBOX/play.pub" 2>/dev/null
  unb64url "$s" > "$SANDBOX/play.sig"
  printf '%s.%s' "$h" "$c" | openssl dgst -sha256 -verify "$SANDBOX/play.pub" -signature "$SANDBOX/play.sig"
}

@test "testflight: compares the marketing version, with the build number shown" {
  store_setup
  asc_key
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -c '[.pinned.value, .live.value, .status]')" '["v0.5.0-g1","0.5.0 (4321)","ok"]'
}

@test "testflight: another marketing version is drift" {
  store_setup
  asc_key
  reply "$(node v0.6.0-g1 SUCCESS 2026-11-03T10:00:00Z)"
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -r .status)" drift
}

@test "testflight: the JWT names the key and carries a 64-byte ES256 signature" {
  store_setup
  asc_key
  "$RS" refresh game
  local jwt h c s
  jwt="$(grep -o 'Bearer [^"]*' "$SANDBOX/curl.config" | tail -1 | cut -d' ' -f2)"
  IFS=. read -r h c s <<<"$jwt"
  assert_equal "$(unb64url "$h" | jq -c '[.alg, .kid]')" '["ES256","KID1"]'
  assert_equal "$(unb64url "$c" | jq -c '[.iss, .aud]')" '["ISS1","appstoreconnect-v1"]'
  assert_equal "$(unb64url "$s" | wc -c)" 64
}

@test "deploys: each carries the commit it shipped and the build its payload names" {
  reply "$(node v2 SUCCESS 2026-11-02T10:00:00Z 4321)" "$(node v1 SUCCESS 2026-11-01T10:00:00Z)" \
    '{"createdAt":"2026-10-31T10:00:00Z","description":"v0","commitOid":"abcdef1234","payload":"not json","ref":{"name":"main"},"latestStatus":{"state":"SUCCESS","logUrl":"","createdAt":"2026-10-31T10:00:00Z"}}'
  "$RS" refresh shop
  assert_equal "$(row shop-prod | jq -c '[.deploys.history[] | [.sha, .build]]')" '[["abcdef1234","4321"],["abcdef1234",null],["abcdef1234",null]]'
}

@test "testflight: a recorded build number decides over the marketing version" {
  store_setup
  asc_key
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z 4321)"
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -c '[.pinned.build, .status]')" '["4321","ok"]'
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z 4400)"
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -r .status)" drift
}

@test "play: a promotion recorded under its versionCode is ok when the builds match, drift when they do not" {
  store_setup
  play_key
  # The promote workflow records the versionCode as the version, so only the build can match.
  reply "$(node 101 SUCCESS 2026-11-02T10:00:00Z 101)"
  "$RS" refresh game
  assert_equal "$(row game-play-internal | jq -c '[.pinned.value, .pinned.build, .live.value, .live.build, .status]')" '["101","101","v0.5.0-g1","101","ok"]'
  # Negative control: an older build recorded is drift, though nothing else changed.
  reply "$(node 90 SUCCESS 2026-11-02T10:00:00Z 90)"
  "$RS" refresh game
  assert_equal "$(row game-play-internal | jq -r .status)" drift
}

@test "store: a channel moved by hand is released, its pin reads manual with the reason" {
  store_setup
  jq '.trackers.game.targets[0].pinned = {"deployed": "manual", "reason": "set in Steamworks"}' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -c '[.pinned.source, .pinned.reason, .live.value, .status]')" '["manual","set in Steamworks","v0.5.0-g1","released"]'
  run "$RS" show game
  assert_line --regexp '^game +beta game-steam-beta +manual +v0\.5\.0-g1 +released'
}

@test "doctor 4c wants a reason on a manual pin" {
  store_setup
  jq '.trackers.game.targets[0].pinned = {"deployed": "manual"} | .trackers.game.targets[1].pinned = {"deployed": "manual", "reason": "by hand"}' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_output --partial 'target "game-steam-beta": {deployed: "manual"} needs a reason'
  refute_output --partial 'target "game-play-internal"'
}

@test "doctor: a tag two projects of one repo list fails, a repo-only key does not count" {
  git -C "$CODE" config user.email t@t; git -C "$CODE" config user.name t
  git -C "$CODE" commit -q --allow-empty -m one
  git -C "$CODE" tag v0.1.0; git -C "$CODE" tag game-v0.2.0
  cat > "$PROJECT_MAP_FILE" <<EOF
{
  "paths": { "$CODE": "code" },
  "trackers": {
    "code": { "system": "none" },
    "api": { "repo": "code", "tagGlob": "v*", "targets": [{"id": "api-prod", "channel": "prod", "pinned": {"tag": true}}] },
    "game": { "repo": "code", "tagGlob": "game-v*", "lab": "game" }
  }
}
EOF
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  refute_output --partial 'one tag, one project'
  jq '.trackers.game.tagGlob = "v0.1*"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  AGENT_DIR="$HOME/agent" run "$REPO_ROOT/.local/bin/project-map-doctor" "$PROJECT_MAP_FILE"
  assert_output --partial "tag v0.1.0 in $CODE is listed by api and game: one tag, one project"
  refute_output --partial 'tag game-v0.2.0'
}

@test "store: a channel moved by hand with no live probe is released, not unknown" {
  store_setup
  jq '.trackers.game.targets[0].pinned = {"deployed": "manual", "reason": "by hand"} | del(.trackers.game.targets[0].live)' \
    "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  "$RS" refresh game
  assert_equal "$(row game-steam-beta | jq -r .status)" released
}

@test "testflight: a build drift restarts when the recorded build moves, and check names both builds" {
  store_setup
  asc_key
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-02T10:00:00Z 4400)"
  "$RS" refresh game
  jq '(.rows[] | select(.id == "game-testflight") | .drift_since) = 1000' "$RELEASE_STATE_DIR/state.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$RELEASE_STATE_DIR/state.json"
  "$RS" refresh game
  assert_equal "$(row game-testflight | jq -r .drift_since)" 1000
  run "$RS" check --grace 0
  assert_output --partial 'DRIFT game game-testflight: pinned v0.5.0-g1 build 4400 live 0.5.0 (4321) build 4321'
  reply "$(node v0.5.0-g1 SUCCESS 2026-11-03T10:00:00Z 4500)"
  "$RS" refresh game
  [ "$(row game-testflight | jq -r .drift_since)" -gt 1000 ]
}

@test "stages: a draft project deployed on any channel is fine, its rungs still named" {
  notes_stub '[{"name": "web", "stage": "draft"}, {"name": "nolab", "stage": ""}]'
  run "$RS" refresh
  assert_success
  run jq -c '.stages_error, .stages.web, .stages.shop' "$RELEASE_STATE_DIR/state.json"
  assert_line --index 0 'null'
  assert_line --index 1 '{"stage":"draft","rungs":["alpha","prod"],"needs":[]}'
  # A project with no stage still has its rungs, for the gate that sets its first stage.
  assert_line --index 2 '{"stage":null,"rungs":[],"needs":[]}'
}

@test "stages: a stage off the ladder or a channel the map does not name judges nothing" {
  notes_stub '[{"name": "web", "stage": "gamma"}]'
  jq '.trackers.web.targets[1].channel = "_comment"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  "$RS" refresh >/dev/null
  run jq -c '.stages.web' "$RELEASE_STATE_DIR/state.json"
  assert_output '{"stage":null,"rungs":["prod"],"needs":[]}'
}

@test "stages: a beta app names the rung nothing serves, and a target above it is no fault" {
  notes_stub '[{"name": "web", "stage": "beta"}]'
  "$RS" refresh >/dev/null
  run jq -c '.stages.web | [.needs, has("ahead")]' "$RELEASE_STATE_DIR/state.json"
  assert_output '[["beta"],false]'
  # Negative control: at prod it still owes beta.
  notes_stub '[{"name": "web", "stage": "prod"}]'
  "$RS" refresh >/dev/null
  run jq -c '.stages.web.needs' "$RELEASE_STATE_DIR/state.json"
  assert_output '["beta"]'
}

@test "stages: a target not read serves no rung, and infra owes none" {
  notes_stub '[{"name": "web", "stage": "alpha"}]'
  KUBE_FAIL=1 "$RS" refresh >/dev/null
  run jq -c '.stages.web | [.rungs, .needs]' "$RELEASE_STATE_DIR/state.json"
  assert_output '[[],["alpha"]]'
  jq '.trackers.web.type = "infra"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  KUBE_FAIL=1 "$RS" refresh >/dev/null
  run jq -c '.stages.web.needs' "$RELEASE_STATE_DIR/state.json"
  assert_output '[]'
}

@test "stages: a k8s target scaled to 0 ready replicas serves no rung (bk-304)" {
  notes_stub '[{"name": "web", "stage": "alpha"}]'
  KUBE_READY= "$RS" refresh >/dev/null
  [ "$(field web-prod .live.ready)" = 0 ]
  # Only the stage rungs read ready: the row still shows the image it runs.
  [ "$(field web-prod .live.value)" = v1.0.0 ]
  run jq -c '.stages.web | [.rungs, .needs]' "$RELEASE_STATE_DIR/state.json"
  assert_output '[[],["alpha"]]'
  # A ready count it cannot parse is unknown, not dead: the rung stays.
  KUBE_READY=x "$RS" refresh >/dev/null
  [ "$(field web-prod .live.ready)" = null ]
  run jq -c '.stages.web.needs' "$RELEASE_STATE_DIR/state.json"
  assert_output '[]'
  # Negative control: one ready replica serves the rung again.
  KUBE_READY=1 "$RS" refresh >/dev/null
  [ "$(field web-prod .live.ready)" = 1 ]
  run jq -c '.stages.web.needs' "$RELEASE_STATE_DIR/state.json"
  assert_output '[]'
}

@test "stages: when notes cannot say, the snapshot says why and still writes its rows" {
  notes_stub '[]'
  NOTES_FAIL=1 run "$RS" refresh
  assert_success
  run jq -c '[.stages, .stages_error, (.rows | length > 0)]' "$RELEASE_STATE_DIR/state.json"
  assert_output '[{},"notes projects --stages printed nothing",true]'
}

@test "provenance: the subcommand lists every tag the project owns, and places a value given" {
  ship "old (#1)" web-v0.9.0
  ship "start (#2)" web-v1.0.0
  commit_tag "hand (#3)" web-v1.0.1 "Kenneth"
  commit_tag "cut (#4)" web-v1.1.0 cut.yml
  run "$RS" provenance web
  assert_success
  assert_equal "$(jq -sc 'map([.tag, .tagger, .provenance])' <<<"$output")" \
    '[["web-v1.1.0","cut.yml","flow"],["web-v1.0.1","Kenneth","outside"],["web-v1.0.0",null,"flow"],["web-v0.9.0",null,"legacy"]]'
  run "$RS" provenance web 1.1.0 1.0.1 0.9.0 abc1234
  assert_success
  assert_equal "$(jq -sc 'map(.provenance)' <<<"$output")" '["flow","outside","legacy","outside"]'
  # --fetch reads a tag the cutter pushed that this checkout has not seen yet.
  local cutter="$SANDBOX/cutter"
  git clone -q "$ORIGIN" "$cutter" 2>/dev/null
  git -C "$cutter" -c user.name=cut.yml -c user.email=c@c tag -a -m cut web-v1.2.0
  git -C "$cutter" push -q origin web-v1.2.0 2>/dev/null
  run "$RS" provenance web
  refute_output --partial web-v1.2.0
  run "$RS" provenance --fetch web
  assert_success
  assert_equal "$(head -1 <<<"$output" | jq -c '[.tag, .provenance]')" '["web-v1.2.0","flow"]'
  # Negative control: a project with no checkout has no tags to list.
  run "$RS" provenance lonely
  assert_failure 2
}
