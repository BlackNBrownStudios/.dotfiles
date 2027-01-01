#!/usr/bin/env bash
# Checks what agent-web's /widget.json serves (hub_core::widget_doc) against the Tilecast widget
# document schema, with the format repo's own checker (spec/test/check.mjs) at the commit
# tests/agent-web/tilecast.rev pins: the schema has one home, the tilecast repo, and this never copies it. Bump the
# pin when the format changes. The document is dumped by an ignored hub-core test that maps cards
# of every shape (a full card, one over every length cap, a failed reader, one still reading, an
# unknown card id). Needs cargo, node and npm; the CI rust job runs it when hub-core is picked.
# The archive of a revision never changes, so one fetched copy is kept in tests/.tilecast, which CI
# caches: a Forgejo outage fails only a run that has no copy of the pinned revision (ar-13227).
# The tilecast repo is public, so the fetch sends no token.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

TILECAST_API=https://git.kennethblack.me/api/v1/repos/kblack0610/tilecast
TILECAST_REV=$(<tests/agent-web/tilecast.rev)
kept="tests/.tilecast/$TILECAST_REV.tar.gz"

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

# A transient answer (any 5xx, Cloudflare's 520 included, which curl --retry skips; a timeout or a
# cut connection) is retried with a warning, up to FETCH_ATTEMPTS; any other fails at once (ci.md
# rule 4). Run 52366508764 died on a 520 before any test ran (ar-11818). The delay is a retry
# backoff: no event says the forge is back.
archive=$kept
if [ ! -f "$kept" ]; then
  archive="$scratch/tilecast.tar.gz"
  FETCH_ATTEMPTS=3 FETCH_RETRY_DELAY=10
  for ((attempt = 1; ; attempt++)); do
    rc=0
    code=$(curl -sSL -o "$archive" -w '%{http_code}' \
      "$TILECAST_API/archive/$TILECAST_REV.tar.gz") || rc=$?
    [ "$rc" -eq 0 ] && [ "$code" = 200 ] && break
    # curl exits: 7 no connect, 28 timeout, 52 empty reply, 55 send failed, 56 receive failed (a reset).
    if [ "$attempt" -ge "$FETCH_ATTEMPTS" ] || ! { [[ $code == 5?? ]] || [[ " 7 28 52 55 56 " == *" $rc "* ]]; }; then
      echo "${GITHUB_ACTIONS:+::error::}tilecast archive fetch failed (HTTP $code, curl $rc) on attempt $attempt of $FETCH_ATTEMPTS" >&2
      exit 1
    fi
    echo "${GITHUB_ACTIONS:+::warning::}tilecast archive fetch got a transient answer (HTTP $code, curl $rc) on attempt $attempt of $FETCH_ATTEMPTS; retrying" >&2
    sleep $((attempt * FETCH_RETRY_DELAY))
  done
fi
tar -xz -C "$scratch" -f "$archive"
# Kept only once it has unpacked, and renamed into place, so a cut download or copy is never the kept one.
if [ "$archive" != "$kept" ]; then
  mkdir -p "${kept%/*}"
  cp "$archive" "$kept.$$"
  mv "$kept.$$" "$kept"
fi
npm ci --silent --no-audit --no-fund --prefix "$scratch/tilecast"

# CI names the packages its Rust gate built hub-core with (tests/rust.sh --packages), so nothing builds again.
read -ra packages <<<"${GATE_PACKAGES:--p hub-core}"
TILECAST_DOC_OUT="$scratch/doc.json" cargo test --quiet --manifest-path .local/src/Cargo.toml "${packages[@]}" --lib \
  widget_doc::tests::dump_for_schema_check -- --ignored --exact
node "$scratch/tilecast/spec/test/check.mjs" "$scratch/doc.json"
