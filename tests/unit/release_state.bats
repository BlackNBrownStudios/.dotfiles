#!/usr/bin/env bats
# release-state: pinned is read from the fetched remote branch, live from the cluster, and a
# failed probe says unknown. kubectl is a stub that prints $KUBE_IMAGE, a tab and $KUBE_READY
# ready replicas (empty for 0, as the API omits it), or fails on KUBE_FAIL=1; gh is a stub that
# prints $GH_REPLY (or fails on GH_FAIL=1); the "remote" is a bare repo in the sandbox, so fetch is real git. The store probes sign and fetch through
# .local/lib/store-auth.sh, which store_sales.bats shares, so a change to it picks both files.
# Split for the shard cap: release_state_part2.bats and release_state_part3.bats hold the rest; the setup, stubs
# and helpers all three use are in release_state/common.bash.

bats_require_minimum_version 1.5.0

load 'release_state/common'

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

@test "refresh: a front that cannot answer (stale or missing) stops it before any write, never a snapshot read all legacy" {
  local fix="$SANDBOX/rs" b before
  mkdir -p "$fix/.local/bin" "$fix/.local/src/release-state"
  cp -r "$REPO_ROOT/.local/lib" "$fix/.local/"
  cp "$REPO_ROOT/.local/src/release-state/release-state" "$fix/.local/src/release-state/"
  for b in "$REPO_ROOT"/.local/bin/*; do [ -e "$fix/.local/bin/${b##*/}" ] || ln -s "$b" "$fix/.local/bin/${b##*/}"; done
  # NEGATIVE CONTROL: the copy with the real front refreshes
  run "$fix/.local/src/release-state/release-state" refresh
  assert_success
  before="$(cat "$RELEASE_STATE_DIR/state.json")"
  ln -sfn /bin/false "$fix/.local/bin/release-state"
  run "$fix/.local/src/release-state/release-state" refresh
  assert_failure
  assert_output --partial "the front cannot answer provenance"
  assert_equal "$(cat "$RELEASE_STATE_DIR/state.json")" "$before"
}

@test "link facts: a long deploy workflow writes no broken pipe when SIGPIPE is ignored, as some launchers leave it" {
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
  # The front reads the map this run read: another map in AGENT_QUEUE_PROJECT_MAP, which the front
  # alone would take first, changes no word.
  jq 'del(.trackers.web.releaseFrom)' "$PROJECT_MAP_FILE" > "$SANDBOX/aq-map"
  run env AGENT_QUEUE_PROJECT_MAP="$SANDBOX/aq-map" "$RS" refresh
  assert_success
  assert_equal "$(jq -c '[.links.versions.web.list[] | [.version, .provenance]]' "$RELEASE_STATE_DIR/state.json")" \
    '[["v0.9.0","legacy"],["v1.0.0","flow"],["v1.1.0","outside"]]'
  # Negative control: with no releaseFrom every lab version is legacy.
  jq 'del(.trackers.web.releaseFrom)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" refresh
  assert_success
  assert_equal "$(jq -c '[.links.versions.web.list[].provenance] | unique' "$RELEASE_STATE_DIR/state.json")" '["legacy"]'
}

@test "link facts: a version note's uncut stamp names where its rows moved, and only a whole-line stamp counts" {
  mkdir -p "$SANDBOX/lab/current/web/versions"
  jq '.trackers.web.lab = "bnb"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  printf '# web\n\n<!-- rolled: 1797533580 -->\n<!-- uncut: v1.1.0 -->\n' > "$SANDBOX/lab/current/web/versions/v1.0.0.md"
  printf '# web\n\nprose naming <!-- uncut: v1.2.0 --> inline\n<!-- rolled: 1797533581 -->\n' > "$SANDBOX/lab/current/web/versions/v1.1.0.md"
  cat > "$SANDBOX/bin/notes" <<EOF2
#!/usr/bin/env bash
case "\$*" in
  "--profile bnb path projects") echo "$SANDBOX/lab/current/" ;;
  "--profile bnb projects --roadmap web --json")
    echo '[{"version":"v1.0.0","state":"shipped"},{"version":"v1.1.0","state":"shipped"},{"version":"v1.2.0","state":"current"}]' ;;
  *) exit 1 ;;
esac
EOF2
  chmod +x "$SANDBOX/bin/notes"
  run "$RS" refresh
  assert_success
  assert_equal "$(jq -c '[.links.versions.web.list[] | [.version, .rolled, .uncut]]' "$RELEASE_STATE_DIR/state.json")" \
    '[["v1.0.0",1797533580,"v1.1.0"],["v1.1.0",1797533581,null]]'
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

@test "a snapshot that does not parse fails check and show, never reads as no drift" {
  mkdir -p "$RELEASE_STATE_DIR"
  echo '{"rows": [' > "$RELEASE_STATE_DIR/state.json"
  run "$RS" check
  assert_failure 1
  assert_output --partial "STALE cannot read the snapshot"
  run "$RS" show
  assert_failure 2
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
  grep -Eq ' drift .*none declared$' <<<"$(sed -n 3p <<<"$output")"
}

@test "a reader that closes the pipe early ends show quietly, never in a panic" {
  "$RS" refresh >/dev/null
  # The pipe's one reader is closed before show starts, so its first write always meets a closed pipe.
  mkfifo "$BATS_TEST_TMPDIR/pipe"
  exec 7<>"$BATS_TEST_TMPDIR/pipe"
  exec 8>"$BATS_TEST_TMPDIR/pipe"
  exec 7>&-
  run --separate-stderr bash -c 'trap "" PIPE; "$1" show 3>&- >&8 8>&-' _ "$RS"
  exec 8>&-
  assert_success
  [ -z "$stderr" ] || fail "stderr: $stderr"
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

@test "changelog: a project with no release tag reads its shipped board versions, and a failed read is an error" {
  notes_stub '{}'
  cat > "$SANDBOX/roadmap.json" <<'EOF'
[{"version": "v0.3.0", "state": "current", "rows": []},
 {"version": "v0.2.0", "state": "shipped", "rows": [
   {"kind": "feat", "title": "a tab", "state": "done", "prs": ["me/app#7"]},
   {"kind": "check", "title": "a watch", "state": "done", "prs": ["me/app#8"]}]},
 {"version": "v0.1.0", "state": "shipped", "rows": []}]
EOF
  run cl web
  assert_success
  assert_equal "$(jq -c '[.tag, .prev, .at, .source, .range, .tags]' <<<"$output")" \
    '["v0.2.0","v0.1.0",null,"board rows","v0.1.0..v0.2.0",["v0.2.0","v0.1.0"]]'
  assert_equal "$(jq -r .text <<<"$output")" $'### Features (1)\n\n- a tab (app#7)\n\nNot listed: 1 check.'
  run "$RS" changelog --list web
  assert_output $'v0.2.0\nv0.1.0'
  # The open version has shipped nothing yet.
  run "$RS" changelog web v0.3.0
  assert_failure 2
  assert_output --partial 'v0.3.0 is not a shipped version of web'
  NOTES_FAIL=1 run "$RS" changelog web
  assert_failure 2
  assert_output --partial 'its board was not read'
  # Negative control: a declared tagGlob that matches nothing is a checkout behind, never the board.
  jq '.trackers.web.tagGlob = "web-v*"' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  run "$RS" changelog web
  assert_failure 2
  assert_output --partial 'web has no release tags though it declares them'
  jq 'del(.trackers.web.tagGlob)' "$PROJECT_MAP_FILE" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP_FILE"
  # Negative control: one release tag, and the board is not read at all.
  ship "first (#1)" web-v1.0.0
  NOTES_FAIL=1 run cl web
  assert_success
  assert_equal "$(jq -c '[.tag, .source]' <<<"$output")" '["web-v1.0.0","merged PRs"]'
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
  # A shallow clone grafted past the tag names the clone, not a tag off the branch (the tools host's
  # platform checkout, 2026-12-18). Removing the graft restores the count.
  git -C "$CLONE" rev-parse HEAD~1 > "$CLONE/.git/shallow"
  run "$RS" refresh web
  assert_success
  run jq -r '.releases.web.ahead | "\(.commits) \(.error)"' "$RELEASE_STATE_DIR/state.json"
  assert_output --regexp '^null /.* is a shallow clone$'
  rm "$CLONE/.git/shallow"
  "$RS" refresh web >/dev/null 2>&1
  assert_equal "$(jq -c '.releases.web.ahead.commits' "$RELEASE_STATE_DIR/state.json")" 2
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
