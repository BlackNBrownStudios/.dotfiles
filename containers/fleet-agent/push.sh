#!/usr/bin/env bash
# push.sh <ref>... -- the image job's push (.github/workflows/fleet-agent.yml): each ref in the order
# given, so the sha tag is complete before :latest moves. A push the registry fails with a transient
# error (a 5xx, a timeout, a reset, closed or broken connection) is retried, up to PUSH_ATTEMPTS per
# ref; any other failure (denied, no such namespace) fails at once. ghcr answered one blob upload
# with 503 and left main red at f64fdc5f with build and smoke green (run 48602282987, ar-8852), and
# dropped one mid-upload ("use of closed network connection") at f9b25a91 (run 49039819659, ar-9378),
# and answered the :latest manifest with "manifest blob unknown" seconds after the sha tag pushed the
# same layers at e3e77366 (run 52905677782, ar-12711), and answered a stage push with a bare "unknown
# blob" at 7c97ce00 (run 52995411775, ar-12904).
# A retry re-sends only the layers the registry lacks. The delay is a retry backoff: no event says
# the registry is back.
set -uo pipefail
PUSH_ATTEMPTS=3
: "${PUSH_RETRY_DELAY:=15}"   # the tests set 0 to run fast
TRANSIENT=': 5[0-9]{2}( |$)|timeout|timed out|connection reset|unexpected EOF|use of closed network connection|broken pipe|blob unknown|unknown blob'

[ $# -gt 0 ] || { echo "usage: push.sh <ref>..." >&2; exit 2; }
log=$(mktemp) || exit 1
trap 'rm -f "$log"' EXIT
for ref in "$@"; do
  attempt=1
  while :; do
    docker push "$ref" 2>&1 | tee "$log"
    [ "${PIPESTATUS[0]}" -ne 0 ] || break
    if [ "$attempt" -ge "$PUSH_ATTEMPTS" ] || ! grep -qiE "$TRANSIENT" "$log"; then
      echo "::error::push of $ref failed on attempt $attempt of $PUSH_ATTEMPTS"
      exit 1
    fi
    echo "::warning::push of $ref hit a transient registry error on attempt $attempt of $PUSH_ATTEMPTS; retrying"
    sleep $((attempt * PUSH_RETRY_DELAY))
    attempt=$((attempt + 1))
  done
done
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
