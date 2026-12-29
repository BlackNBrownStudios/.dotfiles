#!/usr/bin/env bats
# release-state, continued from release_state.bats: tag and deploy provenance, pinned history, released,
# changelog edge cases, doctor 4c and deploys. The setup, stubs and helpers are in release_state/common.bash.
# shard-seconds: 60 (the sum of its tests' JUnit means over main runs 50000314882 to 50200703052; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'release_state/common'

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

@test "provenance: a monorepo app's tags are held to the cut workflow on its own key, before its repo's (ar-11678)" {
  ship "start (#2)" web-v1.0.0
  commit_tag "cut (#3)" web-v1.0.1 cut-web.yml
  commit_tag "repo cut (#4)" web-v1.0.2 cut.yml
  # The lane keys a monorepo app by project, as bnb-studios in bnb-platform: no infra row.
  printf '{"web": {"cut_workflow": "cut-web.yml"}}' > "$RELEASE_CUT_CONF"
  run "$RS" provenance web
  assert_success
  assert_equal "$(jq -sc 'map([.tag, .provenance])' <<<"$output")" '[["web-v1.0.2","outside"],["web-v1.0.1","flow"],["web-v1.0.0","flow"]]'
  # Negative control: with only the repo's row, the repo's workflow is the cutter, as a playground game's.
  printf '{"infra": {"cut_workflow": "cut.yml"}}' > "$RELEASE_CUT_CONF"
  run "$RS" provenance web
  assert_success
  assert_equal "$(jq -sc 'map([.tag, .provenance])' <<<"$output")" '[["web-v1.0.2","flow"],["web-v1.0.1","outside"],["web-v1.0.0","flow"]]'
}

@test "provenance: a started line with no cut workflow in the release-cut registry says so" {
  ship "start (#2)" web-v1.0.0
  export RELEASE_CUT_CONF="$SANDBOX/no-such.json"
  run "$RS" refresh web
  assert_success
  assert_equal "$(jq -r '.releases.web.note' "$RELEASE_STATE_DIR/state.json")" "no cut_workflow for web or its repo infra in $SANDBOX/no-such.json"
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
  # The door refresh reads for a Deployment: <value> <epoch> pairs, the same rule.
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
