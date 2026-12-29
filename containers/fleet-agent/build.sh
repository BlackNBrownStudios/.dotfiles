#!/usr/bin/env bash
# build.sh build|push -- the image job's build and push (.github/workflows/fleet-agent.yml).
#
#   build   the Containerfile's stages `base` and `tools`, each pulled as $IMAGE-<stage>:<key> when the registry
#           has the image for its content key (stage-key.sh), built and tagged with it when not (a `base` built is
#           built on the `os` stage, pulled or built the same way); then the final image from them, tagged
#           $IMAGE:$GITHUB_SHA and $IMAGE:latest. A pull that fails for any reason (no
#           image, no login: a fork's PR token reads no package) is a build, so the result is the same image
#           and only its cost differs. Every stage built here is listed in $FLEET_AGENT_BUILT (but see below).
#   push    the stages built here, then the sha tag, then :latest (push.sh). Run only after the smoke passed, so a
#           stage that does not make a worker is never what a later run starts from.
#
# FLEET_AGENT_PUSH_STAGES=1 (a main push) pushes each stage as soon as it is built, ahead of the smoke: a cold
# build that then runs past the job's limit still leaves its stages for the next run, which converges instead of
# repeating them. A stage that proves wrong is deleted by tag (README, Troubleshooting). The daily run does not:
# its fresh base has met no smoke, so it is pushed with the rest, after.
# FLEET_AGENT_REFRESH=1 (the daily schedule run) builds `os` and `base` even where the registry has their keys,
# so the apt packages, the harnesses (claude, codex, opencode, agy), pnpm, uv and kubectl move up a day at a time
# as they did when every run built them; the keys alone move only with packages.conf and the installer.
# Why stages are images and not a docker layer cache: a light-pool dind pod starts with an empty cache (the
# same work took 10 to 30 times longer there on a crowded node: apt 227-300 s against 16 s, firefox-esr 13 min
# against 33 s, agent-panel 9 min against 18 s; 8 of 40 runs hit the 45 minute limit, ar-10569).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
: "${IMAGE:?IMAGE is the final image name, e.g. ghcr.io/<owner>/fleet-agent}"
built=${FLEET_AGENT_BUILT:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/fleet-agent-built.refs}
containerfile=$here/Containerfile
FLEET_AGENT_REFRESH=${FLEET_AGENT_REFRESH:-}
FLEET_AGENT_PUSH_STAGES=${FLEET_AGENT_PUSH_STAGES:-}

# The stage each stage is built on when it is built, as <stage>:<its build arg>; a pulled stage needs none of it.
declare -A built_on=([base]=os:OS_IMAGE)

# stage <name> <ref var> [build args...]: set <ref var> to the stage image for its key, pulled or built.
stage() {
  local name=$1 var=$2 ref on
  shift 2
  ref="$IMAGE-$name:$("$here/stage-key.sh" "$name")"
  if ! { [ -n "$FLEET_AGENT_REFRESH" ] && [ "$name" != tools ]; } && docker pull -q "$ref" >/dev/null 2>&1; then
    echo "build: $name pulled from $ref"
  else
    on=${built_on[$name]:-}
    if [ -n "$on" ]; then
      stage "${on%%:*}" on_ref
      set -- --build-arg "${on#*:}=$on_ref" "$@"
    fi
    echo "build: $name built as $ref"
    docker build -f "$containerfile" --target "$name" "$@" -t "$ref" "$repo"
    if [ -n "$FLEET_AGENT_PUSH_STAGES" ]; then "$here/push.sh" "$ref"; else echo "$ref" >>"$built"; fi
  fi
  printf -v "$var" '%s' "$ref"
}

case ${1:-} in
  build)
    : "${GITHUB_SHA:?GITHUB_SHA is the commit the image is tagged with}"
    : >"$built"
    stage base base_ref
    stage tools tools_ref --build-arg "BASE_IMAGE=$base_ref"
    docker build -f "$containerfile" --build-arg "FLEET_REV=$GITHUB_SHA" \
      --build-arg "BASE_IMAGE=$base_ref" --build-arg "TOOLS_IMAGE=$tools_ref" \
      -t "$IMAGE:$GITHUB_SHA" -t "$IMAGE:latest" "$repo"
    ;;
  push)
    : "${GITHUB_SHA:?GITHUB_SHA is the commit the image is tagged with}"
    refs=()
    [ ! -s "$built" ] || mapfile -t refs <"$built"
    "$here/push.sh" "${refs[@]}" "$IMAGE:$GITHUB_SHA" "$IMAGE:latest"
    ;;
  *)
    echo "usage: build.sh build|push" >&2
    exit 2
    ;;
esac
