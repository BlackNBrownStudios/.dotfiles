# shellcheck shell=bash
# release-state test fixtures: the setup, the sandbox repos, the kubectl, gh and notes stubs, the project
# map and the helpers that release_state.bats, its _part2 and _part3 and release_state_pins.bats run
# against. Each loads this file at its top; setup calls release_state_setup after sandbox_init, and
# every other helper here needs that call to have run.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/store'
  sandbox_init basic
  release_state_setup
}

release_state_setup() {
  [ -n "${SANDBOX-}" ] || { echo "release_state_setup: run sandbox_init first" >&2; return 1; }
  # shellcheck disable=SC2034 # read by the tests that load this
  RS="$REPO_ROOT/.local/bin/release-state"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export RELEASE_STATE_DIR="$HOME/agent/releases"
  export WATCH_DIR="$HOME/agent/watches" WATCH_STATE_DIR="$HOME/state/watch-companion"
  mkdir -p "$WATCH_DIR" "$WATCH_STATE_DIR"

  ORIGIN="$SANDBOX/origin.git"
  CLONE="$SANDBOX/repos/infra"
  git init -q --bare -b main "$ORIGIN"
  git clone -q "$ORIGIN" "$CLONE" 2>/dev/null
  git -C "$CLONE" config user.email t@t; git -C "$CLONE" config user.name t
  mkdir -p "$CLONE/apps/web"
  manifest v1.0.0
  cat > "$CLONE/apps/web/kustomization.yaml" <<'EOF'
images:
  - name: reg/other
    newTag: o-9
  - name: reg/web
    newTag: "pre-abc"
EOF
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm init; git -C "$CLONE" push -q origin main 2>/dev/null

  cat > "$SANDBOX/bin/kubectl" <<'EOF'
#!/usr/bin/env bash
[ "${KUBE_FAIL:-0}" = 1 ] && exit 1
# The ready count rides behind a tab only when the probe asks for it, so a jsonpath that lost
# the suffix reads as an image with no ready count.
case "$*" in
  *'{"\t"}{.status.readyReplicas}'*) printf '%s\t%s' "${KUBE_IMAGE:-reg/web:v1.0.0}" "${KUBE_READY-1}" ;;
  *) printf '%s' "${KUBE_IMAGE:-reg/web:v1.0.0}" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/kubectl"

  gh_script <<'EOF'
printf '%s\n' "$*" >> "$SANDBOX/gh.calls"
[ "${GH_FAIL:-0}" = 1 ] && exit 1
empty='{"data":{"repository":{"deployments":{"nodes":[]}}}}'
printf '%s' "${GH_REPLY:-$empty}"
EOF
  export SANDBOX
  # The tag fetch on a refresh must not dial out: CODE's origin is a GitHub ssh URL.
  export GIT_SSH_COMMAND=false

  # Never fetched: only its origin URL is read, to name the repo the history lives in.
  CODE="$SANDBOX/repos/code"
  git init -q -b main "$CODE"
  git -C "$CODE" remote add origin git@github.com:acme/code.git

  export PROJECT_MAP_FILE="$HOME/project-map.json"
  write_map '"telemetry": []'
  # The release-cut lane's registry: who cuts each repo's tags, what provenance holds a tag to.
  export RELEASE_CUT_CONF="$HOME/release-cut.json"
  printf '{"infra": {"cut_workflow": "cut.yml"}, "code": {"cut_workflow": "cut.yml"}}' > "$RELEASE_CUT_CONF"
}

# manifest <tag> - the Flux-style pin in the working tree (not committed).
manifest() { printf 'spec:\n  values:\n    image:\n      tag: %s\n' "$1" > "$CLONE/apps/web/helmrelease.yaml"; }

# push_pin <tag> - move the pin on the remote only; the local checkout stays behind.
push_pin() {
  local tmp="$SANDBOX/pusher"
  rm -rf "$tmp"; git clone -q "$ORIGIN" "$tmp" 2>/dev/null
  git -C "$tmp" config user.email t@t; git -C "$tmp" config user.name t
  printf 'spec:\n  values:\n    image:\n      tag: %s\n' "$1" > "$tmp/apps/web/helmrelease.yaml"
  git -C "$tmp" commit -qam bump; git -C "$tmp" push -q origin main 2>/dev/null
}

write_map() {
  cat > "$PROJECT_MAP_FILE" <<EOF
{
  "channels": { "_comment": "c", "alpha": "alpha", "preview": "alpha", "internal": "alpha", "beta": "beta", "prod": "prod" },
  "paths": { "$CLONE": "infra", "$CODE": "code" },
  "trackers": {
    "_comment": "a string value",
    "infra": { "system": "none" },
    "web": { "repo": "infra", "type": "app", "releaseFrom": "v1.0.0", "targets": [
      {"id": "web-prod", "channel": "prod", "pinned": {"repo": "infra", "branch": "main", "path": "apps/web/helmrelease.yaml"}, "live": {"k8s": {"context": "c", "namespace": "n", "deployment": "web"}}, $1},
      {"id": "web-preview", "channel": "preview", "pinned": {"repo": "infra", "path": "apps/web/kustomization.yaml", "image": "reg/web"}, "live": {"k8s": {"context": "c", "namespace": "n", "deployment": "webp"}}, "telemetry": []}
    ]},
    "lonely": { "type": "app" },
    "shop": { "repo": "code", "targets": [
      {"id": "shop-prod", "channel": "prod", "pinned": {"repo": "infra", "branch": "main", "path": "apps/web/helmrelease.yaml"}}
    ]}
  }
}
EOF
}

# notes_stub <stats-json> - `notes` answers the ladder, each lab project's stage, and
# any project's roadmap from $SANDBOX/roadmap.json;
# NOTES_FAIL=1 makes it answer nothing.
notes_stub() {
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
[ "${NOTES_FAIL:-0}" = 1 ] && exit 1
case "$*" in
  "projects --stages") echo "draft dev alpha beta prod" ;;
  "projects --stats --json") cat "$SANDBOX/stats.json" ;;
  "projects --roadmap "*" --json") cat "$SANDBOX/roadmap.json" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  printf '%s' "$1" > "$SANDBOX/stats.json"
}

row() { jq -c --arg id "$1" '.rows[] | select(.id == $id)' "$RELEASE_STATE_DIR/state.json"; }
field() { row "$1" | jq -r "$2"; }

# ship <subject> <tag> - one commit, then the tag on it (local only: changelog reads local tags).
ship() {
  echo "$1" >> "$CLONE/log.txt"
  git -C "$CLONE" add -A; git -C "$CLONE" commit -qm "$1"
  git -C "$CLONE" tag "$2"
}

cl() { "$RS" changelog --json "$@"; }

# land <git commit args> - a commit that changes a file, so a path-limited log sees it.
land() { echo "$RANDOM" >> "$CLONE/log.txt"; git -C "$CLONE" add -A; git -C "$CLONE" commit -q "$@"; }

# commit_tag <msg> <tag> <tagger> - a commit and an annotated tag in CLONE by that tagger.
commit_tag() {
  echo "$1" >> "$CLONE/log.txt"
  git -C "$CLONE" commit -qam "$1"
  git -C "$CLONE" -c user.name="$3" tag -a -m "$1" "$2"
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
