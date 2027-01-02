#!/usr/bin/env bash
# cargo-cache.sh - the cargo cache of tests.yml's rust job, and queue-bin-save's fleet fronts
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
# packs from (default the workspace). RESTORE_SECS ends a restore, every request and the unpack, after that
# many seconds as a miss, its tar dead, for a caller that has another source and will write the same paths.
#
# The cache is an OCI image under kblab-ci/dotfiles/<name> whose layers are tar.gz files, moved with curl over the
# registry's HTTP API, so the runner needs no docker and a layer is never stored twice. The cargo cache is one layer.
# With CACHE_PATHS each path is a layer of its own, titled with the path, and a restore fetches only the layers of the
# paths it names, so a job that runs one front does not pull all of them (274 MB took 171 s on a busy pool node and ran
# the job past its 5 minutes, ar-13583). A layer with no title is always fetched. A tag is <prefix>-<UTC stamp>-<key>, each a 16-hex sha256 of RESTORE_KEYS and
# KEY (a tag holds 128 characters, a key about 150): an exact restore takes the newest tag of the
# key, a prefix restore the newest of the restore-keys (none when they are empty), as actions/cache
# does. cache-hit is true only for an exact key. How long a tag stays is the
# registry's retention, per repo (home-config apps/ci-registry/README.md).
# A restore or lookup that cannot reach the registry, or a layer whose digest does not match, is a
# miss with a warning: the job compiles cold, as on any cache miss. A failed save fails the step, unless the
# registry holds its tag: it may refuse a second write, as when a first try landed and its answer was lost.
# One request a run is tried again, when its answer was transient (twice), and each layer stored or
# fetched gives that try back, since the requests grow with the layers (ar-13583): a job that needs a handed-over
# binary has no cold path, so one reset connection must not fail it (ar-11057). Every try ends within 30 s
# of a stall, but nothing bounds the unpack: only a restore with RESTORE_SECS is sure to end inside a 1-minute
# step limit. This is the one home of the fleet fronts' times; the workflows cite it.
# measured: 41 whole saves of the 250 MB fleet fronts, 13 to 37 s, and 9 restores, 7 in 9 to 16 s and 2 past
# 60 s (one cut at its step's 1 minute, one whose unpack ended at 67 s), 2026-12-30 to 2027-01-01.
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
# of its own paths holds built binaries, keyed by their caller (fleet-bin), and takes no prefix.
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

# twice <cmd...>: run it with its stderr in $tmp/err, and once more, when that names a transient
# answer: a timeout or stall (curl 28), a connection cut short (18, 52, 55, 56) or a 5xx (ci.md, Red
# handling 4). Once a run; each layer stored or fetched gives the try back. The warning goes to fd 3, the script's own stdout, since callers capture the rest.
TRANSIENT='curl: \((18|28|52|55|56)\)|returned error: 5[0-9][0-9]|^HTTP 5[0-9][0-9]'
exec 3>&1
last_err() { tail -n 1 "$tmp/err"; }
twice() {
  "$@" 2>"$tmp/err" && return 0
  # A file, not a variable: a caller may run this in a subshell.
  if [ -e "$tmp/retried" ] || ! grep -qE "$TRANSIENT" "$tmp/err"; then return 1; fi
  : >"$tmp/retried"
  echo "::warning::cargo cache: a registry request ($1) failed, trying once more: $(last_err)" >&3
  "$@" 2>"$tmp/err"
}

# miss <why>: a restore or lookup that got nothing, with a warning on the run's annotations and the
# why in cache-miss, so a caller that cannot go cold (fleet-bin) tells a dead registry from no copy.
miss() {
  echo "::warning::cargo cache: registry miss, $*"
  echo "cache-miss=$*" >>"$GITHUB_OUTPUT"
  exit 0
}

# left <most>: the seconds a restore may still take, 1 to <most>; <most> with no RESTORE_SECS.
left() {
  local s=$1
  [ -z "${RESTORE_SECS-}" ] || s=$((RESTORE_SECS - SECONDS))
  echo $((s < 1 ? 1 : s > $1 ? $1 : s))
}

# tags: every tag of the repo; none before its first push (the registry answers 404).
tags() {
  local code
  code=$(curl -q -sS --connect-timeout 10 --max-time "$(left 30)" -K <(auth) -o "$tmp/tags.json" -w '%{http_code}' "$base/tags/list") || return 1
  case $code in
    200) jq -r '.tags // [] | .[]' "$tmp/tags.json" ;;
    404) ;;
    *) echo "HTTP $code" >&2 && return 1 ;;
  esac
}

# manifest <tag>: the tag's manifest into $tmp.
manifest() { reg --max-time "$(left 30)" -H 'Accept: application/vnd.oci.image.manifest.v1+json' -o "$tmp/manifest.json" "$base/manifests/$1"; }
# layer <digest>: the layer into $tmp. A stall below 1 MB/s for 30 s ends it; the LAN moves it in seconds.
layer() { reg -L --max-time "$(left 300)" --speed-limit 1000000 --speed-time 30 -o "$tmp/layer.tgz" "$base/blobs/$1"; }
# unpack: $tmp/layer.tgz into DIR. timeout returns once tar is dead, so nothing writes DIR after a miss. It
# says nothing itself, so a cut (124, or 137 when tar had to be killed) is named here.
unpack() {
  local rc=0
  if [ -z "${RESTORE_SECS-}" ]; then
    tar -xzf "$tmp/layer.tgz" -C "$DIR"
    return
  fi
  timeout -k 5 "$(left "$RESTORE_SECS")" tar -xzf "$tmp/layer.tgz" -C "$DIR" || rc=$?
  # A 137 before the limit is someone else's kill (out of memory), not ours.
  if [ "$rc" = 124 ] || { [ "$rc" = 137 ] && [ "$SECONDS" -ge "$RESTORE_SECS" ]; }; then
    echo "cut at the restore's limit of $RESTORE_SECS s (restore-secs)" >&2
  fi
  return "$rc"
}

# wanted_layers: the digests of the manifest's layers this restore takes, one a line: each with no title, and each
# titled with one of the paths. Fails on a manifest that names no layer.
wanted_layers() {
  jq -er --arg paths "$(paths)" '($paths | split("\n")) as $want
    | if (.layers | length) > 0 then .layers else error("no layer") end
    | [.[] | (.annotations["org.opencontainers.image.title"] // null) as $t
        | select($t == null or ($want | index([$t]) != null)) | .digest // "none"] | join("\n")' "$tmp/manifest.json"
}

# cache_fetch: lookup or restore the tag pick_tag takes.
cache_fetch() {
  local list tag how start layers digest size=0
  list=$(twice tags) || miss "listing $base failed: $(last_err)"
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
  twice manifest "$tag" ||
    miss "reading the manifest of $tag failed: $(last_err)"
  layers=$(wanted_layers 2>/dev/null) || miss "the manifest of $tag is not JSON naming a layer"
  [ -n "$layers" ] || miss "$tag holds none of $(paths | paste -sd' ')"
  while read -r digest; do
    [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || miss "the manifest of $tag is not JSON naming a layer"
    twice layer "$digest" ||
      miss "fetching $tag failed after $((SECONDS - start)) s: $(last_err)"
    rm -f "$tmp/retried"
    [ "sha256:$(sha256sum "$tmp/layer.tgz" | cut -d' ' -f1)" = "$digest" ] || miss "a layer of $tag does not match its digest $digest"
    size=$((size + $(stat -c %s "$tmp/layer.tgz")))
    unpack 2>"$tmp/err" || miss "unpacking $tag failed after $((SECONDS - start)) s: $(last_err)"
  done <<<"$layers"
  [ "$how" != exact ] || hit=true
  echo "cargo cache: registry hit ($how match) $tag, $size B in $((SECONDS - start)) s"
}

# upload <file> <digest>: one blob. The registry takes one it already holds.
upload() {
  local loc sep
  loc=$(reg --max-time 30 -X POST -o /dev/null -D - "$base/blobs/uploads/" | tr -d '\r' | sed -n 's/^[Ll]ocation: *//p') || return 1
  [ -n "$loc" ] || { echo "the registry started no upload at $base/blobs/uploads/" >&2; return 1; }
  case $loc in /*) loc="http://$REGISTRY$loc" ;; esac
  case $loc in *\?*) sep='&' ;; *) sep='?' ;; esac
  reg --max-time 600 --speed-limit 1000000 --speed-time 30 -X PUT -H 'Content-Type: application/octet-stream' -T "$1" -o /dev/null "$loc${sep}digest=$2"
}

# add_layer <title> <path>...: the paths as one gzip -1 layer (hashed as it is written), uploaded and added to
# $tmp/layers. An empty title is none.
add_layer() {
  local title=$1 digest size
  shift
  digest="sha256:$(tar -c "$@" | gzip -1 | tee "$tmp/layer.tgz" | sha256sum | cut -d' ' -f1)" || return 1
  size=$(stat -c %s "$tmp/layer.tgz")
  total=$((total + size))
  twice upload "$tmp/layer.tgz" "$digest" || return 1
  rm -f "$tmp/retried"
  # bounded: the byte count of one file
  jq -n --arg d "$digest" --argjson s "$size" --arg t "$title" '
    {mediaType: "application/vnd.oci.image.layer.v1.tar+gzip", digest: $d, size: $s}
    + if $t == "" then {} else {annotations: {"org.opencontainers.image.title": $t}} end' >>"$tmp/layers"
}

# push_layers: a layer for each path that exists with CACHE_PATHS, else one of them all.
push_layers() {
  local p have all=()
  while read -r p; do
    # shellcheck disable=SC2206  # the globs in paths are meant to expand here
    have=($p)
    [ ${#have[@]} -gt 0 ] && [ -e "${have[0]}" ] || continue
    if [ -n "${CACHE_PATHS-}" ]; then add_layer "$p" "${have[@]}" || return 1; else all+=("${have[@]}"); fi
  done < <(paths)
  [ ${#all[@]} -eq 0 ] || add_layer '' "${all[@]}"
}

# held <tag>: the registry has the tag. It says nothing, so last_err stays the push's.
held() { reg --max-time 30 -I -H 'Accept: application/vnd.oci.image.manifest.v1+json' -o /dev/null "$base/manifests/$1" 2>/dev/null; }

# cache_save: the paths that exist, under a new tag.
cache_save() {
  local start=$SECONDS total=0 tag
  shopt -s nullglob
  cd "$DIR"
  printf '{}' >"$tmp/config"
  : >"$tmp/layers"
  tag="$(h16 "$RESTORE_KEYS")-$(date -u +%Y%m%dT%H%M%SZ)-$(h16 "$KEY")"
  if twice upload "$tmp/config" "$EMPTY" && push_layers; then
    [ -s "$tmp/layers" ] || { echo "::error::cargo cache: none of $(paths | paste -sd' ') exists to save"; exit 1; }
    jq -s --arg e "$EMPTY" '{
      schemaVersion: 2,
      mediaType: "application/vnd.oci.image.manifest.v1+json",
      artifactType: "application/vnd.kblab.cargo-cache.v1",
      config: {mediaType: "application/vnd.oci.empty.v1+json", digest: $e, size: 2},
      layers: .
    }' "$tmp/layers" >"$tmp/manifest.json"
    if twice reg --max-time 30 -X PUT -H 'Content-Type: application/vnd.oci.image.manifest.v1+json' --data-binary @"$tmp/manifest.json" -o /dev/null "$base/manifests/$tag" || held "$tag"; then
      echo "cargo cache: pushed $tag for $KEY, $total B in $((SECONDS - start)) s"
      return
    fi
  fi
  echo "::error::cargo cache: pushing $tag to $base failed after $((SECONDS - start)) s: $(last_err)"
  exit 1
}

case $mode in save) cache_save ;; *) cache_fetch ;; esac
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
