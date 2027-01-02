#!/usr/bin/env bash
# registry-digest.sh <host:port>/<repo>:<tag> - prints <host:port>/<repo>@sha256:<digest>, what the LAN
# registry's tag names now; a failure, its cause on stderr, when the tag is not there or nothing answers.
# Env PASSWORD is the login's (user ci), sent on a pipe, never on a command line.
# Why curl: `docker manifest inspect` prints no digest for an image index, and a refused push prints none at all.
set -euo pipefail
ref=${1:?usage: registry-digest.sh <host:port>/<repo>:<tag>}
name=${ref%:*} tag=${ref##*:}
accept='application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json'
accept+=', application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json'
head=$(printf 'Authorization: Basic %s\n' "$(printf 'ci:%s' "${PASSWORD:?}" | base64 -w0)" |
  curl -q -fsS --connect-timeout 10 --max-time 30 -I -H @- -H "Accept: $accept" "http://${name%%/*}/v2/${name#*/}/manifests/$tag")
digest=$(tr -d '\r' <<<"$head" | sed -nE 's/^docker-content-digest: *(sha256:[0-9a-f]{64})$/\1/Ip')
[ -n "$digest" ] || { echo "the registry named no digest for $ref" >&2; exit 1; }
echo "$name@$digest"
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
