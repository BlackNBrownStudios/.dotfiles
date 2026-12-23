#!/usr/bin/env bash
# cargo-cache.sh - the cargo cache of tests.yml's rust job and the notes-bin action, and queue-bin-save's fleet fronts
# (.github/actions/fleet-bin), kept in the LAN registry.
#
#   cargo-cache.sh paths                      the cached paths, one a line (actions/cache reads them too)
#   cargo-cache.sh root                       the prefix action.yml puts on the key and restore-keys: the directory
#                                             cargo builds under and a colon, nothing with CACHE_PATHS set
#   cargo-cache.sh pick <key> <restore-keys>  tag names on stdin; prints the tag a restore takes and
#                                             "exact" or "prefix", nothing when none fits
#   cargo-cache.sh lookup|restore|save        env REGISTRY (host:port), PASSWORD (login `ci`), KEY,
#                                             RESTORE_KEYS; lookup and restore write cache-hit to $GITHUB_OUTPUT,
#                                             and cache-miss=<why> when the registry failed them
# Env CACHE_NAME picks the cache (default cargo-target, the repo kblab-ci/dotfiles/<name>),
# CACHE_PATHS replaces the paths (one a line), and CACHE_DIR is where a restore unpacks and a save
# packs from (default the workspace).
#
# The cache is an OCI image under kblab-ci/dotfiles/<name> whose one layer is a tar.gz of the
# paths, moved with curl over the registry's HTTP API, so the runner needs no docker and the layer is
# never stored twice. A tag is <prefix>-<UTC stamp>-<key>, each a 16-hex sha256 of RESTORE_KEYS and
# KEY (a tag holds 128 characters, a key about 150): an exact restore takes the newest tag of the
# key, a prefix restore the newest of the restore-keys (none when they are empty), as actions/cache
# does. cache-hit is true only for an exact key. The registry's retention keeps a repo's 3 newest
# tags and any pulled in 7 days (home-config apps/ci-registry).
# A restore or lookup that cannot reach the registry, or a layer whose digest does not match, is a
# miss with a warning: the job compiles cold, as on any cache miss. A failed save fails the step.
# Why: actions/cache on a pool pod fetched the ~500 MB cache from Azure blob storage over the
# WAN, and its SDK gives each 4 MiB GET 100 s with no retry: 4 of 31 light-pod restores failed on
# one stalled GET ("The operation cannot be completed in timeout.", ar-5867).
set -euo pipefail

NAME=kblab-ci/dotfiles/${CACHE_NAME:-cargo-target}
DIR=${CACHE_DIR:-${GITHUB_WORKSPACE:-.}}
EMPTY='sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a'  # the OCI empty config, "{}"

h16() { printf '%s' "$1" | sha256sum | cut -c1-16; }

pick_tag() {
  local k p all tag
  k=$(h16 "$1") p=$(h16 "$2")
  # Oldest first by the stamp (field 2), not by the prefix hash the tag starts with.
  all=$(grep -E '^[0-9a-f]{16}-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{16}$' | sort -t- -k2,2 -k1,1 -k3,3 || true)
  tag=$(grep -E -- "-$k\$" <<<"$all" | tail -n 1 || true)
  if [ -n "$tag" ]; then
    echo "$tag exact"
  elif [ -n "$2" ]; then
    tag=$(grep -E -- "^$p-" <<<"$all" | tail -n 1 || true)
    [ -z "$tag" ] || echo "$tag prefix"
  fi
}

paths() {
  if [ -n "${CACHE_PATHS-}" ]; then
    grep -v '^[[:space:]]*$' <<<"$CACHE_PATHS"
  else
    printf '%s\n' .cargo-ci/registry .cargo-ci/git .local/src/target '.local/src/*/target'
  fi
}

# Cargo's fingerprints hold absolute paths, so a target built under one directory is compiled again under
# another, and an exact hit is never saved again: every run would pay it (ar-11381). In a job container
# (the image's marker) tests/docker.sh builds in the checkout, else in its `docker run` at /work. A cache
# of its own paths holds built binaries, keyed by their caller (fleet-bin), and takes no prefix. With
# LINUX_RUNNER_JOB_POD unset and LINUX_RUNNER_RUST set, only rust builds in a job container, so the notes
# build matches no cache and compiles cold: accepted, as it fits its job's cap.
root() {
  [ -z "${CACHE_PATHS-}" ] || return 0
  if [ -n "${COCKPIT_TEST_DISPOSABLE-}" ]; then printf '%s:\n' "${GITHUB_WORKSPACE:?}"; else echo /work:; fi
}

[ "${1-}" = paths ] && { paths; exit 0; }
[ "${1-}" = root ] && { root; exit 0; }
[ "${1-}" = pick ] && [ $# -eq 3 ] && { pick_tag "$2" "$3"; exit 0; }
case "${1-}" in lookup | restore | save) mode=$1 ;; *)
  echo "usage: cargo-cache.sh paths | root | pick <key> <restore-keys> | lookup|restore|save" >&2
  exit 2
  ;;
esac
: "${REGISTRY:?}" "${PASSWORD:?}" "${KEY:?}" "${GITHUB_OUTPUT:?}"
RESTORE_KEYS=${RESTORE_KEYS-}
base="http://$REGISTRY/v2/$NAME"
tmp=$(mktemp -d "${RUNNER_TEMP:-/tmp}/cargo-cache.XXXXXX")
# A restore or lookup writes cache-hit once, on any way out.
hit=false
trap '[ "$mode" = save ] || echo "cache-hit=$hit" >>"$GITHUB_OUTPUT"; rm -rf "$tmp"' EXIT

# The login goes to curl as a config file on a pipe, never on its command line. -q (first) skips a
# ~/.curlrc, so the timeouts here are the whole story (tests/Dockerfile's retries 8 times).
auth() {
  local p=${PASSWORD//\\/\\\\}
  printf 'user = "ci:%s"\n' "${p//\"/\\\"}"
}
reg() { curl -q -fsS --connect-timeout 10 -K <(auth) "$@"; }

# miss <why>: a restore or lookup that got nothing, with a warning on the run's annotations and the
# why in cache-miss, so a caller that cannot go cold (fleet-bin) tells a dead registry from no copy.
miss() {
  echo "::warning::cargo cache: registry miss, $*"
  echo "cache-miss=$*" >>"$GITHUB_OUTPUT"
  exit 0
}

# tags: every tag of the repo; none before its first push (the registry answers 404).
tags() {
  local code
  code=$(curl -q -sS --connect-timeout 10 --max-time 30 -K <(auth) -o "$tmp/tags.json" -w '%{http_code}' "$base/tags/list") || return 1
  case $code in
    200) jq -r '.tags // [] | .[]' "$tmp/tags.json" ;;
    404) ;;
    *) echo "HTTP $code" >&2 && return 1 ;;
  esac
}

# cache_fetch: lookup or restore the tag pick_tag takes.
cache_fetch() {
  local list tag how start digest size
  list=$(tags 2>"$tmp/err") || miss "listing $base failed: $(tail -n 1 "$tmp/err")"
  read -r tag how <<<"$(pick_tag "$KEY" "$RESTORE_KEYS" <<<"$list")" || true
  if [ -z "${tag-}" ]; then
    echo "cargo cache: registry miss, no tag for $KEY or under $RESTORE_KEYS"
    exit 0
  fi
  if [ "$mode" = lookup ]; then
    [ "$how" != exact ] || hit=true
    echo "cargo cache: registry holds $tag ($how match)"
    exit 0
  fi
  start=$SECONDS
  reg --max-time 30 -H 'Accept: application/vnd.oci.image.manifest.v1+json' -o "$tmp/manifest.json" "$base/manifests/$tag" 2>"$tmp/err" ||
    miss "reading the manifest of $tag failed: $(tail -n 1 "$tmp/err")"
  digest=$(jq -r '.layers[0].digest // empty' "$tmp/manifest.json" 2>/dev/null) || digest=
  [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || miss "the manifest of $tag is not JSON naming a layer"
  # A stall below 1 MB/s for 30 s ends the transfer; the LAN moves the layer in seconds.
  reg -L --max-time 300 --speed-limit 1000000 --speed-time 30 -o "$tmp/layer.tgz" "$base/blobs/$digest" 2>"$tmp/err" ||
    miss "fetching $tag failed after $((SECONDS - start)) s: $(tail -n 1 "$tmp/err")"
  [ "sha256:$(sha256sum "$tmp/layer.tgz" | cut -d' ' -f1)" = "$digest" ] || miss "the layer of $tag does not match its digest $digest"
  size=$(stat -c %s "$tmp/layer.tgz")
  tar -xzf "$tmp/layer.tgz" -C "$DIR" 2>"$tmp/err" || miss "unpacking $tag failed: $(tail -n 1 "$tmp/err")"
  [ "$how" != exact ] || hit=true
  echo "cargo cache: registry hit ($how match) $tag, $size B in $((SECONDS - start)) s"
}

# upload <file> <digest>: one blob, unless the repo holds it already.
upload() {
  local loc sep
  reg --head -o /dev/null "$base/blobs/$2" 2>/dev/null && return 0
  loc=$(reg -X POST -o /dev/null -D - "$base/blobs/uploads/" | tr -d '\r' | sed -n 's/^[Ll]ocation: *//p')
  [ -n "$loc" ] || { echo "::error::the registry started no upload at $base/blobs/uploads/"; exit 1; }
  case $loc in /*) loc="http://$REGISTRY$loc" ;; esac
  case $loc in *\?*) sep='&' ;; *) sep='?' ;; esac
  reg --max-time 600 -X PUT -H 'Content-Type: application/octet-stream' -T "$1" -o /dev/null "$loc${sep}digest=$2"
}

# cache_save: the paths that exist, as one gzip -1 layer (hashed as it is written) under a new tag.
cache_save() {
  local start=$SECONDS have=() p digest size tag
  shopt -s nullglob
  cd "$DIR"
  # shellcheck disable=SC2046  # the globs in paths are meant to expand here
  for p in $(paths); do
    if [ -e "$p" ]; then have+=("$p"); fi
  done
  [ ${#have[@]} -gt 0 ] || { echo "::error::cargo cache: none of $(paths | paste -sd' ') exists to save"; exit 1; }
  digest="sha256:$(tar -c "${have[@]}" | gzip -1 | tee "$tmp/layer.tgz" | sha256sum | cut -d' ' -f1)"
  size=$(stat -c %s "$tmp/layer.tgz")
  printf '{}' >"$tmp/config"
  tag="$(h16 "$RESTORE_KEYS")-$(date -u +%Y%m%dT%H%M%SZ)-$(h16 "$KEY")"
  jq -n --arg d "$digest" --slurpfile s <(printf '%s\n' "$size") --arg e "$EMPTY" '{
    schemaVersion: 2,
    mediaType: "application/vnd.oci.image.manifest.v1+json",
    artifactType: "application/vnd.kblab.cargo-cache.v1",
    config: {mediaType: "application/vnd.oci.empty.v1+json", digest: $e, size: 2},
    layers: [{mediaType: "application/vnd.oci.image.layer.v1.tar+gzip", digest: $d, size: $s[0]}]
  }' >"$tmp/manifest.json"
  if upload "$tmp/config" "$EMPTY" && upload "$tmp/layer.tgz" "$digest" &&
    reg --max-time 60 -X PUT -H 'Content-Type: application/vnd.oci.image.manifest.v1+json' --data-binary @"$tmp/manifest.json" -o /dev/null "$base/manifests/$tag"; then
    echo "cargo cache: pushed $tag for $KEY, $size B in $((SECONDS - start)) s"
  else
    echo "::error::cargo cache: pushing $tag to $base failed after $((SECONDS - start)) s"
    exit 1
  fi
}

case $mode in save) cache_save ;; *) cache_fetch ;; esac
