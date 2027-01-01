#!/usr/bin/env bash
# build.sh plan|build|push -- the image job's runner choice, build and push (.github/workflows/fleet-agent.yml).
#
#   plan    the stages `build` would build here, one name a line, read from the registry without a pull (a
#           manifest per key): nothing when both pull. `os` is not asked: it is built only under a `base` build,
#           which is listed already. The workflow runs the image job GitHub-hosted when any
#           is listed, since a cold stage on a crowded light-pool pod (1 core booked, no limit) ran out the job's
#           45 minutes (run 52406263792: the tools compile took 2210 s where run 52403869407 took 343 s; ar-11876).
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

# stage_ref <name>: the stage image for its content key
stage_ref() { echo "$IMAGE-$1:$("$here/stage-key.sh" "$1")"; }
# fresh <name>: this run builds <name> whatever the registry holds (the daily run's os and base)
fresh() { [ -n "$FLEET_AGENT_REFRESH" ] && [ "$1" != tools ]; }
# The stage each stage is built on when it is built, as <stage>:<its build arg>; a pulled stage needs none of it.
declare -A built_on=([base]=os:OS_IMAGE)

# stage <name> <ref var> [build args...]: set <ref var> to the stage image for its key, pulled or built.
stage() {
  local name=$1 var=$2 ref on
  shift 2
  ref=$(stage_ref "$name")
  if ! fresh "$name" && docker pull -q "$ref" >/dev/null 2>&1; then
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
  plan)
    for name in base tools; do
      if fresh "$name" || ! docker manifest inspect "$(stage_ref "$name")" >/dev/null 2>&1; then echo "$name"; fi
    done
    ;;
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
    echo "usage: build.sh plan|build|push" >&2
    exit 2
    ;;
esac
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
