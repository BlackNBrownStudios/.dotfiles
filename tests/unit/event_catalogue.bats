#!/usr/bin/env bats
# event-catalogue: the events each product sends, read from the analytics rows of the department
# catalog. The fixture is a tiny platform checkout (a types.ts with a product-scoped group and a
# group that carries a property) and a playground doc with a Usage events table, each a git clone
# whose origin/main holds the sources: the build reads that branch, so a test that edits a source
# publishes it.

# publish <dir>...: commit the checkout's tree and push it, which moves its origin/main.
publish() {
  local d
  for d in "$@"; do
    git -C "$d" add -A && git -C "$d" -c user.name=t -c user.email=t@t commit -qm fixture --allow-empty \
      && git -C "$d" push -q origin HEAD:main || return 1
  done
}

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  EC="$REPO_ROOT/.local/bin/event-catalogue"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json" DEPARTMENTS_TSV="$SANDBOX/departments.tsv"
  export EVENT_CATALOGUE_DIR="$SANDBOX/out" AGENTCTL_STATE_DIR="$SANDBOX/agentctl"
  local plat="$SANDBOX/platform" play="$SANDBOX/playground"
  mkdir -p "$plat/analytics" "$play/docs"
  cat > "$plat/analytics/types.ts" <<'TS'
export const Unrelated = { NOT_AN_EVENT: 'not_an_event' } as const;

export const AnalyticsEvents = {
  // Authentication events
  USER_SIGNED_UP: 'user_signed_up',
  USER_LOGGED_IN: 'user_logged_in',

  // Alpha specific events
  HOMECARE_VIEWED: 'homecare_viewed',

  // Mobile app install banner on the web (all carry a `platform` property)
  APP_BANNER_SHOWN: 'app_banner_shown',
} as const;

export type AnalyticsEventName = string;
TS
  cat > "$play/docs/online.md" <<'MD'
# Online

## Usage events

| Kind | When | Props |
|---|---|---|
| `session_start`, `session_end` | the app starts, quits | `seconds` on the end |
| `join_failed` | the connect panel gives up | `reason`: `unreachable`, `port` or `timeout` |

## Code

| `not_in_table` | x | y |
MD
  local d
  for d in "$plat" "$play"; do
    git init -q --bare -b main "$d.git" && git init -q -b main "$d" && git -C "$d" remote add origin "$d.git"
  done
  publish "$plat" "$play"
  cat > "$PROJECT_MAP_FILE" <<EOF2
{"paths": {"$plat": "fixture-platform", "$play": "fixture-playground"}, "trackers": {}}
EOF2
  printf 'analytics\tfixture-platform:analytics/types.ts\tfile\talpha\tx\nanalytics\tfixture-platform:analytics/types.ts\tfile\tbeta\tx\nanalytics\tfixture-playground:docs/online.md\tfile\tplayground\tx\nanalytics\tperf-round\trunner\t*\tx\n' > "$DEPARTMENTS_TSV"
}

names() { jq -r '[.events[].name] | sort | join(",")' "$EVENT_CATALOGUE_DIR/$1.json"; }

@test "build writes one file per product, and a product-scoped group goes to that product only" {
  run "$EC" build
  assert_success
  assert_output --partial 'alpha: 4 events'
  assert_output --partial 'beta: 3 events'
  assert_equal "$(names alpha)" 'app_banner_shown,homecare_viewed,user_logged_in,user_signed_up'
  assert_equal "$(names beta)" 'app_banner_shown,user_logged_in,user_signed_up'
}

@test "a group heading that says its events carry a property gives them that property" {
  "$EC" build
  run jq -c '.events[] | select(.name == "app_banner_shown") | [.group, .props]' "$EVENT_CATALOGUE_DIR/beta.json"
  assert_output '["Mobile app install banner on the web",["platform"]]'
  run jq -c '.events[] | select(.name == "user_signed_up") | .props' "$EVENT_CATALOGUE_DIR/beta.json"
  assert_output '[]'
}

@test "a Usage events table row gives each of its kinds an event, props read up to the first colon" {
  "$EC" build
  assert_equal "$(names playground)" 'join_failed,session_end,session_start'
  run jq -c '.events[] | select(.name == "join_failed") | .props' "$EVENT_CATALOGUE_DIR/playground.json"
  assert_output '["reason"]'
}

@test "only the named const and table are read, and the catalogue records its sources" {
  "$EC" build
  run jq -r '[.events[].name] | index("not_an_event"), index("not_in_table")' "$EVENT_CATALOGUE_DIR/alpha.json" "$EVENT_CATALOGUE_DIR/playground.json"
  assert_output $'null\nnull\nnull\nnull'
  run jq -c '.sources' "$EVENT_CATALOGUE_DIR/playground.json"
  assert_output '["fixture-playground:docs/online.md"]'
}

@test "a source is read as merged on the default branch, never from a stale or edited checkout (ar-2940)" {
  # The live platform checkout sat detached 83 commits behind develop, so a source merged since then
  # read as missing and the runner turned fleet-liveness red.
  local plat="$SANDBOX/platform"
  mkdir -p "$plat/docs" && cp "$SANDBOX/playground/docs/online.md" "$plat/docs/usage.md"
  publish "$plat"
  git -C "$plat" checkout -q --detach HEAD~1
  [ ! -e "$plat/docs/usage.md" ]
  : > "$plat/analytics/types.ts"
  printf 'analytics\tfixture-platform:docs/usage.md\tfile\tgamma\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_success
  assert_equal "$(names gamma)" 'join_failed,session_end,session_start'
  assert_equal "$(names alpha)" 'app_banner_shown,homecare_viewed,user_logged_in,user_signed_up'
}

@test "build fetches each source repo first, so a source merged upstream since the last fetch is read" {
  local up="$SANDBOX/upstream"
  git clone -q "$SANDBOX/platform.git" "$up"
  mkdir -p "$up/docs" && cp "$SANDBOX/playground/docs/online.md" "$up/docs/usage.md"
  publish "$up"
  ! git -C "$SANDBOX/platform" cat-file -e origin/main:docs/usage.md
  printf 'analytics\tfixture-platform:docs/usage.md\tfile\tgamma\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_success
  assert_equal "$(names gamma)" 'join_failed,session_end,session_start'
}

@test "a failed fetch is said, and the build reads the branch as last fetched" {
  git -C "$SANDBOX/platform" remote set-url origin "$SANDBOX/no-such-remote.git"
  run "$EC" build
  assert_success
  assert_output --partial 'fixture-platform: fetch of origin/main failed; reading it as last fetched'
  assert_equal "$(names alpha)" 'app_banner_shown,homecare_viewed,user_logged_in,user_signed_up'
}

@test "check passes for a product with a catalogue and fails for one without" {
  "$EC" build
  run "$EC" check alpha
  assert_success
  run "$EC" check ndt-calculator
  assert_failure
  run "$EC" show alpha
  assert_output --partial '"project":"alpha"'
}

@test "negative control: a source that cannot be read writes no file, says so, and fails the build" {
  printf 'analytics\tfixture-platform:analytics/gone.ts\tfile\tghost\tx\nanalytics\tuncloned-repo:a.ts\tfile\tghost2\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_failure
  assert_output --partial 'ghost: cannot read fixture-platform:analytics/gone.ts'
  assert_output --partial 'ghost2: cannot read uncloned-repo:a.ts'
  assert_output --partial 'fixture-platform: analytics/gone.ts is not on origin/main'
  assert_output --partial 'uncloned-repo: no checkout in the project map'
  [ ! -e "$EVENT_CATALOGUE_DIR/ghost.json" ]
  [ ! -e "$EVENT_CATALOGUE_DIR/ghost2.json" ]
  [ -f "$EVENT_CATALOGUE_DIR/alpha.json" ]
}

@test "under agentctl, build declares WORKED, or FAILED naming the product; a hand run declares nothing" {
  local out="$AGENTCTL_STATE_DIR/event-catalogue/last-outcome"
  run "$EC" build
  assert_success
  [ ! -e "$out" ]
  AGENTCTL_NAME=event-catalogue run "$EC" build
  assert_success
  [ "$(cat "$out")" = WORKED ]
  printf 'analytics\tfixture-platform:analytics/gone.ts\tfile\tghost\tx\n' >> "$DEPARTMENTS_TSV"
  AGENTCTL_NAME=event-catalogue run "$EC" build
  assert_failure
  [ "$(cat "$out")" = FAILED ]
  run grep -h 'unreadable: ghost' -r "$AGENTCTL_STATE_DIR/event-catalogue"
  assert_success
}

@test "under agentctl, a build that dies (no department catalog) declares FAILED, not STALLED" {
  rm -f "$DEPARTMENTS_TSV"
  AGENTCTL_NAME=event-catalogue run "$EC" build
  assert_failure
  [ "$(cat "$AGENTCTL_STATE_DIR/event-catalogue/last-outcome")" = FAILED ]
}

@test "a types.ts with no AnalyticsEvents const is an error, not an empty catalogue" {
  : > "$SANDBOX/platform/analytics/types.ts"
  publish "$SANDBOX/platform"
  run "$EC" build
  assert_failure
  assert_output --partial 'no events in fixture-platform:analytics/types.ts'
  [ ! -e "$EVENT_CATALOGUE_DIR/alpha.json" ]
}

@test "a doc with the sends-no-events marker is a catalogue check accepts, flagged sends_nothing (ar-7192)" {
  local plat="$SANDBOX/platform"
  printf '# Analytics\n\nNo events by design.\n\n<!-- event-catalogue: sends no events -->\n' > "$plat/docs-none.md"
  publish "$plat"
  printf 'analytics\tfixture-platform:docs-none.md\tfile\tquiet\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_success
  assert_output --partial 'quiet: sends no events (declared)'
  run jq -c '[.events, .sends_nothing]' "$EVENT_CATALOGUE_DIR/quiet.json"
  assert_output '[[],true]'
  run "$EC" check quiet
  assert_success
  run jq -e 'has("sends_nothing")' "$EVENT_CATALOGUE_DIR/alpha.json"
  assert_failure
}

@test "negative control: a doc with no marker and no events, or marker plus events, still fails check (ar-7192)" {
  local plat="$SANDBOX/platform"
  printf '# Analytics\n\nNothing here.\n' > "$plat/docs-empty.md"
  printf '<!-- event-catalogue: sends no events -->\n\n## Usage events\n\n| Kind | When | Props |\n|---|---|---|\n| `x_event` | now | `a` |\n' > "$plat/docs-both.md"
  publish "$plat"
  printf 'analytics\tfixture-platform:docs-empty.md\tfile\tblank\tx\nanalytics\tfixture-platform:docs-both.md\tfile\tliar\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_failure
  assert_output --partial 'blank: no events in fixture-platform:docs-empty.md'
  assert_output --partial 'liar: fixture-platform:docs-both.md declares no events but lists some'
  run "$EC" check blank
  assert_failure
  run "$EC" check liar
  assert_failure
}

@test "a product with a marker source and an events source is an ordinary catalogue (ar-7192)" {
  local plat="$SANDBOX/platform"
  printf '<!-- event-catalogue: sends no events -->\n' > "$plat/docs-none.md"
  publish "$plat"
  printf 'analytics\tfixture-platform:docs-none.md\tfile\tbeta\tx\n' >> "$DEPARTMENTS_TSV"
  "$EC" build
  assert_equal "$(names beta)" 'app_banner_shown,user_logged_in,user_signed_up'
  run jq -e 'has("sends_nothing")' "$EVENT_CATALOGUE_DIR/beta.json"
  assert_failure
}

@test "a missing department catalog is an error" {
  rm "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_failure
  assert_output --partial 'no department catalog'
}

@test "one unreadable source of a product writes no file for it, and drops the last good one" {
  "$EC" build
  [ -f "$EVENT_CATALOGUE_DIR/beta.json" ]
  printf 'analytics\tfixture-platform:analytics/gone.ts\tfile\tbeta\tx\n' >> "$DEPARTMENTS_TSV"
  run "$EC" build
  assert_failure
  assert_output --partial 'beta: cannot read fixture-platform:analytics/gone.ts'
  [ ! -e "$EVENT_CATALOGUE_DIR/beta.json" ]
  run "$EC" check beta
  assert_failure
  [ -f "$EVENT_CATALOGUE_DIR/alpha.json" ]
}

@test "a note comment inside a group does not change the group or its scope" {
  sed -i 's|^  HOMECARE_VIEWED|  // TODO: rename this one\n  HOMECARE_VIEWED|' "$SANDBOX/platform/analytics/types.ts"
  publish "$SANDBOX/platform"
  "$EC" build
  assert_equal "$(names beta)" 'app_banner_shown,user_logged_in,user_signed_up'
  run jq -r '.events[] | select(.name == "homecare_viewed") | .group' "$EVENT_CATALOGUE_DIR/alpha.json"
  assert_output 'Alpha specific events'
}

@test "a value with a backslash and quotes stays valid JSON" {
  sed -i "s|^  USER_SIGNED_UP: 'user_signed_up',|  USER_SIGNED_UP: 'user\\\\\\\\up\"x',|" "$SANDBOX/platform/analytics/types.ts"
  grep -q 'USER_SIGNED_UP' "$SANDBOX/platform/analytics/types.ts"
  publish "$SANDBOX/platform"
  run "$EC" build
  assert_success
  run jq -r '.events[] | select(.name | startswith("user\\")) | .name' "$EVENT_CATALOGUE_DIR/alpha.json"
  assert_output 'user\\up"x'
}

@test "show and check take a project name, never a path, and help works without jq" {
  run "$EC" check ../x
  assert_failure
  assert_output --partial 'not a project name'
  run "$EC" show 'a/b'
  assert_failure
  mkdir -p "$BATS_TEST_TMPDIR/nojq"
  local t; for t in sed dirname realpath; do ln -s "$(command -v $t)" "$BATS_TEST_TMPDIR/nojq/$t"; done
  PATH="$BATS_TEST_TMPDIR/nojq" run /bin/bash "$EC" --help
  assert_success
  assert_output --partial 'write ~/.agent/event-catalogue'
}
