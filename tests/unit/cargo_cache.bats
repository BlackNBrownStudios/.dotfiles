#!/usr/bin/env bats
# .github/actions/cargo-cache/cargo-cache.sh: the cargo cache in the LAN registry (ar-5867). Which
# tag a restore takes, the paths the Actions cache reads too, and that a registry that does not
# answer is a miss for a restore but a failure for a save. No registry runs here: the dead one is a
# closed loopback port.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/cargo-cache.sh"
}

h16() { printf '%s' "$1" | sha256sum | cut -c1-16; }

@test "pick takes the key's newest tag, else the newest under the restore-keys, else none" {
  local k=cargo-target-Linux-t-l1 p=cargo-target-Linux-t- K P O tags
  K=$(h16 "$k") P=$(h16 "$p") O=$(h16 cargo-target-Linux-t-l0)
  # A tag of the key under another prefix still is the key; a tag off the pattern is no cache.
  tags="$P-20261101T000000Z-$K
$P-20261102T000000Z-$O
0000000000000000-20261103T000000Z-$K
$P-20261104T000000Z-$O
latest
$P-20261105T000000Z-${K}0"
  run "$SUBJECT" pick "$k" "$p" <<<"$tags"
  assert_success
  assert_output "0000000000000000-20261103T000000Z-$K exact"
  # Negative control: with the key's tags gone it is a restore-keys match, the prefix's newest.
  run "$SUBJECT" pick "$k" "$p" < <(grep -v -- "-$K\$" <<<"$tags")
  assert_success
  assert_output "$P-20261104T000000Z-$O prefix"
  run "$SUBJECT" pick "$k" cargo-target-Linux-u- < <(grep -v -- "-$K\$" <<<"$tags")
  assert_success
  assert_output ''
  run "$SUBJECT" pick "$k" "$p" </dev/null
  assert_success
  assert_output ''
}

@test "pick with empty restore-keys takes the exact key or nothing (the fleet-bin fetch)" {
  local k=fleet-bin-abc K O
  K=$(h16 "$k") O=$(h16 fleet-bin-old)
  run "$SUBJECT" pick "$k" '' <<<"$(h16 '')-20261101T000000Z-$K"
  assert_success
  assert_output "$(h16 '')-20261101T000000Z-$K exact"
  # Negative control: an older key's tag under the same empty prefix is not taken.
  run "$SUBJECT" pick "$k" '' <<<"$(h16 '')-20261102T000000Z-$O"
  assert_success
  assert_output ''
}

@test "paths lists what the cache holds, and an unknown mode is a usage error" {
  run "$SUBJECT" paths
  assert_success
  assert_output $'.cargo-ci/registry\n.cargo-ci/git\n.local/src/target\n.local/src/*/target'
  # CACHE_PATHS replaces them, blank lines dropped.
  CACHE_PATHS=$'a/b\n\n  \nc' run "$SUBJECT" paths
  assert_success
  assert_output $'a/b\nc'
  run "$SUBJECT" fetch
  assert_failure 2
}

@test "a registry that does not answer is a miss with a warning for a restore, and fails a save" {
  export GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" REGISTRY=127.0.0.1:1 PASSWORD=x KEY=k RESTORE_KEYS=p
  export RUNNER_TEMP="$BATS_TEST_TMPDIR" GITHUB_WORKSPACE="$BATS_TEST_TMPDIR/ws"
  mkdir -p "$GITHUB_WORKSPACE/.cargo-ci/registry"
  for mode in restore lookup; do
    : >"$GITHUB_OUTPUT"
    run "$SUBJECT" "$mode"
    assert_success
    assert_output --partial '::warning::cargo cache: registry miss, listing http://127.0.0.1:1/'
    assert_regex "$(sed -n 1p "$GITHUB_OUTPUT")" '^cache-miss=listing http://127\.0\.0\.1:1/v2/kblab-ci/dotfiles/cargo-target failed: curl: '
    assert_equal "$(sed -n 2p "$GITHUB_OUTPUT")" cache-hit=false
  done
  run "$SUBJECT" save
  assert_failure 1
  assert_output --partial '::error::'
  # Nothing is left in RUNNER_TEMP but what the test made.
  run find "$RUNNER_TEMP" -maxdepth 1 -name 'cargo-cache.*'
  assert_output ''
}

# flaky_registry: a curl on PATH that is a registry holding one tag of KEY; the calls numbered in FAIL
# (space separated) print ERR, by default a reset connection's line, and fail. $STUB/args keeps each call's arguments.
flaky_registry() {
  mkdir -p "$BATS_TEST_TMPDIR/bin" "$BATS_TEST_TMPDIR/src/a" "$BATS_TEST_TMPDIR/ws"
  export STUB="$BATS_TEST_TMPDIR" TAG
  TAG="$(h16 '')-20261101T000000Z-$(h16 k)"
  echo binary >"$STUB/src/a/notes"
  tar -C "$STUB/src" -czf "$STUB/blob" a/notes
  printf '{"tags":["%s"]}' "$TAG" >"$STUB/tags"
  printf '{"layers":[{"digest":"sha256:%s"}]}' "$(sha256sum "$STUB/blob" | cut -d' ' -f1)" >"$STUB/manifest"
  cat >"$STUB/bin/curl" <<'SH'
#!/usr/bin/env bash
for a; do
  [ "${prev-}" != -o ] || out=$a
  [ "${prev-}" != -X ] || verb=$a
  case $a in http://*) url=$a ;; esac
  prev=$a
done
n=$(($(cat "$STUB/calls" 2>/dev/null || echo 0) + 1))
echo "$n" >"$STUB/calls"
echo "$*" >>"$STUB/args"
case " ${FAIL-} " in *" $n "*) echo "${ERR:-curl: (56) Recv failure: Connection reset by peer}" >&2; exit 22 ;; esac
case "${verb:-GET} $url" in
  "GET "*/tags/list) cat "$STUB/tags" >"$out"; printf 200 ;;
  "GET "*/manifests/*) cat "$STUB/manifest" >"$out" ;;
  "GET "*/blobs/*) cat "$STUB/blob" >"$out" ;;
  "POST "*) printf 'Location: /v2/up\r\n' ;;
esac
SH
  chmod +x "$STUB/bin/curl"
  export PATH="$STUB/bin:$PATH" GITHUB_OUTPUT="$STUB/out" REGISTRY=registry:1 PASSWORD=x KEY=k RESTORE_KEYS=
  export RUNNER_TEMP="$STUB" GITHUB_WORKSPACE="$STUB/ws" CACHE_PATHS=a/notes
}

@test "one reset connection costs a restore or a save a second try, two fail it (ar-11057)" {
  flaky_registry
  # The tag list, the manifest and the layer, each reset once.
  for FAIL in 1 2 3; do
    export FAIL
    rm -rf "$STUB/calls" "$STUB/ws/a" "$GITHUB_OUTPUT"
    run "$SUBJECT" restore
    assert_success
    assert_line --partial '::warning::cargo cache: a registry request ('
    assert_line --partial 'trying once more: curl: (56) Recv failure'
    assert_equal "$(cat "$GITHUB_OUTPUT")" cache-hit=true
    assert_equal "$(cat "$STUB/ws/a/notes")" binary
  done
  # A save's calls: the config's POST and PUT, the layer's, the manifest's PUT.
  for FAIL in 1 2 3 4 5; do
    rm -f "$STUB/calls"
    run "$SUBJECT" save
    assert_success
    assert_line --regexp '^::warning::cargo cache: a registry request .*trying once more: curl: .56. Recv failure'
    assert_line --partial 'cargo cache: pushed '
  done
  # Negative control: no reset, no warning.
  FAIL=
  rm -rf "$STUB/calls" "$STUB/ws/a" "$GITHUB_OUTPUT"
  run "$SUBJECT" restore
  assert_success
  refute_output --partial '::warning::'
  # Negative control: the same call reset twice is a miss for a restore and fails a save.
  FAIL='1 2'
  rm -f "$STUB/calls" "$GITHUB_OUTPUT"
  run "$SUBJECT" restore
  assert_success
  assert_output --partial 'registry miss, listing '
  assert_equal "$(tail -n 1 "$GITHUB_OUTPUT")" cache-hit=false
  rm -f "$STUB/calls"
  run "$SUBJECT" save
  assert_failure 1
  assert_output --partial '::error::cargo cache: pushing '
}

@test "only a transient answer is tried again, and once a run (ar-11057)" {
  flaky_registry
  export FAIL ERR
  cp -r "$STUB/src/a" "$STUB/ws/"
  # A save's calls: 1 the config's POST, 2 its PUT, 3 the layer's POST, 4 its PUT, 5 the manifest's PUT.
  # A timeout and a 5xx, on the layer's PUT.
  for ERR in 'curl: (28) Operation too slow' 'curl: (22) The requested URL returned error: 503'; do
    FAIL=4
    rm -f "$STUB/calls"
    run "$SUBJECT" save
    assert_success
    assert_line --partial "trying once more: $ERR"
  done
  # A refused login, a missing repo and a closed port fail at once, with the cause on the error.
  for ERR in 'curl: (22) The requested URL returned error: 401' 'curl: (22) The requested URL returned error: 404' 'curl: (7) Failed to connect'; do
    FAIL=4
    rm -f "$STUB/calls"
    run "$SUBJECT" save
    assert_failure 1
    refute_output --partial 'trying once more'
    assert_line --regexp '^::error::cargo cache: pushing '
    assert_output --partial " s: $ERR"
    assert_equal "$(cat "$STUB/calls")" 4
  done
  # Two requests that each fail once: the config's POST is call 1 and again 2, so the layer's PUT is
  # call 5, and no try is left for it.
  ERR='' FAIL='1 5'
  rm -f "$STUB/calls"
  run "$SUBJECT" save
  assert_failure 1
  assert_equal "$(grep -c 'trying once more' <<<"$output")" 1
  assert_equal "$(cat "$STUB/calls")" 5
}

@test "every registry request ends within 30 s of a stall (ar-11057)" {
  flaky_registry
  run "$SUBJECT" restore
  assert_success
  run "$SUBJECT" save
  assert_success
  # A restore's 3 requests and a save's 5, none without a limit.
  assert_equal "$(wc -l <"$STUB/args")" 8
  run grep -vE -- '--max-time 30 |--speed-limit 1000000 --speed-time 30 ' "$STUB/args"
  assert_output ''
}

@test "a restore whose unpack outlasts its limit is a miss that leaves no tar writing (ar-10108)" {
  flaky_registry
  export RESTORE_SECS=1
  # A tar that never ends by itself on a busy disk: it reads a pipe this test holds open.
  mkfifo "$STUB/hang"
  exec 7<>"$STUB/hang"
  printf '#!/usr/bin/env bash\necho $$ >"$STUB/tar.pid"\nread -r _ <"$STUB/hang"\n' >"$STUB/bin/tar"
  chmod +x "$STUB/bin/tar"
  run timeout 20 "$SUBJECT" restore
  assert_success
  assert_line --regexp "^::warning::cargo cache: registry miss, unpacking $TAG failed after [0-9]+ s: cut at the restore's limit of 1 s \\(restore-secs\\)\$"
  assert_equal "$(tail -n 1 "$GITHUB_OUTPUT")" cache-hit=false
  # The tag list, the manifest and the layer each took no more than the limit.
  assert_equal "$(grep -c -- '--max-time 1 ' "$STUB/args")" 3
  run kill -0 "$(cat "$STUB/tar.pid")"
  assert_failure
  exec 7>&-
  # A tar that fails, or that something else kills, inside the limit keeps its own cause.
  printf '#!/usr/bin/env bash\necho "tar: disk full" >&2\nexit 2\n' >"$STUB/bin/tar"
  RESTORE_SECS=20 run "$SUBJECT" restore
  assert_line --partial ' s: tar: disk full'
  printf '#!/usr/bin/env bash\nkill -9 $$\n' >"$STUB/bin/tar"
  RESTORE_SECS=20 run "$SUBJECT" restore
  assert_line --partial "registry miss, unpacking $TAG failed after "
  refute_output --partial "the restore's limit"
  # Negative control: the same limit with a tar that ends is a hit.
  rm "$STUB/bin/tar" "$GITHUB_OUTPUT"
  RESTORE_SECS=20 run "$SUBJECT" restore
  assert_success
  assert_equal "$(cat "$GITHUB_OUTPUT")" cache-hit=true
  assert_equal "$(cat "$STUB/ws/a/notes")" binary
}

@test "each layer stored or fetched gives the second try back (ar-13583)" {
  flaky_registry
  export FAIL CACHE_PATHS=$'a/notes\na/more'
  mkdir -p "$STUB/ws/a"
  echo 1 >"$STUB/ws/a/notes"
  echo 2 >"$STUB/ws/a/more"
  # Calls: 1 and 2 the config, 3 the first layer's POST and 4 again, 5 its PUT, 6 the second's POST and 7 again.
  FAIL='3 6' run "$SUBJECT" save
  assert_success
  assert_equal "$(grep -c 'trying once more' <<<"$output")" 2
  # Negative control: two resets inside one layer, its POST (5, again 6) and its PUT (7), fail the save.
  rm -f "$STUB/calls"
  FAIL='5 7' run "$SUBJECT" save
  assert_failure 1
  assert_equal "$(grep -c 'trying once more' <<<"$output")" 1
  assert_equal "$(cat "$STUB/calls")" 7
  # A restore of two layers: 1 the tags, 2 the manifest, 3 the first layer and 4 again, 5 the second and 6 again.
  jq -c '.layers += .layers' "$STUB/manifest" >"$STUB/two" && mv "$STUB/two" "$STUB/manifest"
  rm -f "$STUB/calls" "$GITHUB_OUTPUT"
  FAIL='3 5' run "$SUBJECT" restore
  assert_success
  assert_equal "$(cat "$GITHUB_OUTPUT")" cache-hit=true
  # Negative control: the second layer reset twice is a miss.
  rm -f "$STUB/calls" "$GITHUB_OUTPUT"
  FAIL='4 5' run "$SUBJECT" restore
  assert_success
  assert_output --partial 'registry miss, fetching '
}

# storing_registry: a curl on PATH that is a registry keeping each blob and manifest it is sent. $STUB/got lists the blobs fetched.
storing_registry() {
  export STUB="$BATS_TEST_TMPDIR" GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" REGISTRY=registry:1 PASSWORD=x KEY=k RESTORE_KEYS=
  export RUNNER_TEMP="$STUB" CACHE_DIR="$STUB/src" PATH="$STUB/bin:$PATH"
  mkdir -p "$STUB/bin" "$STUB/blobs" "$STUB/src/rel" "$STUB/ws"
  cat >"$STUB/bin/curl" <<'SH'
#!/usr/bin/env bash
verb=GET
for a; do
  case ${prev-} in -o) out=$a ;; -X) verb=$a ;; -T) body=$a ;; --data-binary) body=${a#@} ;; esac
  case $a in http://*) url=$a ;; esac
  prev=$a
done
case "$verb $url" in
  "GET "*/tags/list) jq -n --arg t "$(cat "$STUB/tag")" '{tags: [$t]}' >"$out"; printf 200 ;;
  "GET "*/manifests/*) cat "$STUB/manifest" >"$out" ;;
  "GET "*/blobs/*) echo "${url##*/}" >>"$STUB/got"; cat "$STUB/blobs/${url##*/}" >"$out" ;;
  "POST "*) printf 'Location: /v2/up\r\n' ;;
  "PUT "*/manifests/*) echo "${url##*/}" >"$STUB/tag"; cp "$body" "$STUB/manifest" ;;
  "PUT "*) cp "$body" "$STUB/blobs/${url##*digest=}" ;;
esac
SH
  chmod +x "$STUB/bin/curl"
  local f
  for f in one two three; do echo "$f" >"$STUB/src/rel/$f"; done
}

@test "a restore of one named path fetches that path's layer alone (ar-13583)" {
  storing_registry
  CACHE_PATHS=$'rel/one\nrel/two\nrel/gone\nrel/three' run "$SUBJECT" save
  assert_success
  assert_equal "$(jq -c '[.layers[].annotations["org.opencontainers.image.title"]]' "$STUB/manifest")" '["rel/one","rel/two","rel/three"]'
  CACHE_DIR="$STUB/ws" CACHE_PATHS=rel/two run "$SUBJECT" restore
  assert_success
  assert_equal "$(cat "$GITHUB_OUTPUT")" cache-hit=true
  assert_equal "$(ls "$STUB/ws/rel")" two
  assert_equal "$(wc -l <"$STUB/got")" 1
  # All the paths are all the layers.
  rm -rf "$STUB/ws/rel" "$GITHUB_OUTPUT"
  CACHE_DIR="$STUB/ws" CACHE_PATHS=$'rel/one\nrel/two\nrel/gone\nrel/three' run "$SUBJECT" restore
  assert_success
  assert_equal "$(ls "$STUB/ws/rel" | xargs)" 'one three two'
  # Negative control: a path the tag does not hold is a miss that names it, never an empty hit.
  rm -f "$GITHUB_OUTPUT"
  CACHE_DIR="$STUB/ws" CACHE_PATHS=rel/gone run "$SUBJECT" restore
  assert_success
  assert_output --partial 'holds none of rel/gone'
  assert_equal "$(tail -n 1 "$GITHUB_OUTPUT")" cache-hit=false
}

@test "the cargo cache stays one untitled layer, which any restore takes (ar-13583)" {
  storing_registry
  mkdir -p "$STUB/src/.cargo-ci/git" "$STUB/src/.local/src/a/target"
  echo a >"$STUB/src/.cargo-ci/git/f"
  echo b >"$STUB/src/.local/src/a/target/f"
  run "$SUBJECT" save
  assert_success
  assert_equal "$(jq -c '[.layers[] | has("annotations")]' "$STUB/manifest")" '[false]'
  CACHE_DIR="$STUB/ws" CACHE_PATHS=rel/one run "$SUBJECT" restore
  assert_success
  assert_equal "$(cat "$STUB/ws/.cargo-ci/git/f" "$STUB/ws/.local/src/a/target/f" | xargs)" 'a b'
}
