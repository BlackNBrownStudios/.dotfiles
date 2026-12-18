#!/usr/bin/env bats
# release-state, continued from release_state.bats: store channels (steam, play, testflight), the stage ladder
# and the provenance subcommand. The setup, stubs and helpers are in release_state/common.bash.
# shard-seconds: 70 (the sum of its tests' JUnit means over main runs 50000314882 to 50200703052; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'release_state/common'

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
