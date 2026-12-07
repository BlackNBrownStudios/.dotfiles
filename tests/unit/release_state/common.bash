# shellcheck shell=bash
# release-state test fixtures: the sandbox repos, the kubectl, gh and notes stubs and the project
# map that release_state.bats runs against. Its setup calls release_state_setup after
# sandbox_init; manifest, push_pin, write_map and notes_stub need that call to have run.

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

# notes_stub <stats-json> - `notes` answers the ladder and each lab project's stage;
# NOTES_FAIL=1 makes it answer nothing.
notes_stub() {
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
[ "${NOTES_FAIL:-0}" = 1 ] && exit 1
case "$*" in
  "projects --stages") echo "draft dev alpha beta prod" ;;
  "projects --stats --json") cat "$SANDBOX/stats.json" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  printf '%s' "$1" > "$SANDBOX/stats.json"
}
