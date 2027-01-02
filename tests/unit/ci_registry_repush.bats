#!/usr/bin/env bats
# A push to a tag the LAN registry already holds is done, whatever the push was told, and the test image is
# used by the digest the registry names (hc-2707). tests/fixtures/registry-stub.py is the registry.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ACTIONS="$BATS_TEST_DIRNAME/../../.github/actions"
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  D="$BATS_TEST_TMPDIR"
  mkdir -p "$D/bin" "$D/ws/a"
  export PATH="$D/bin:$PATH" GITHUB_OUTPUT="$D/out" RUNNER_TEMP="$D" PASSWORD=x
  : >"$GITHUB_OUTPUT"
}

teardown() { [ -n "${SRV_PID:-}" ] && kill "$SRV_PID" 2>/dev/null || true; }

# serve [closed|flaky]: the stub registry, at $REGISTRY
serve() {
  [ -z "${SRV_PID:-}" ] || { kill "$SRV_PID"; wait "$SRV_PID" 2>/dev/null || true; }
  coproc SRV { exec python3 -I "$BATS_TEST_DIRNAME/../fixtures/registry-stub.py" "$@" 3>&-; }  # fd 3 closed, or bats waits on it
  read -r port <&"${SRV[0]}"  # blocks until it has bound its port
  export REGISTRY="127.0.0.1:$port"
}

# seed_step <id> <body>: the action's reg or push step as a seed, with a docker whose push PUTs <body> as the tag's manifest
seed_step() {
  cat >"$D/bin/docker" <<'SH'
#!/usr/bin/env bash
[ "$1" = push ] || exit 0
ref=${*: -1} name=${ref%:*}
curl -q -fsS -X PUT --data-binary "$BODY" "http://${name%%/*}/v2/${name#*/}/manifests/${ref##*:}"
SH
  chmod +x "$D/bin/docker"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
print([s for s in steps if s.get("id") == sys.argv[2]][0]["run"])' "$ACTIONS/test-image/action.yml" "$1" >"$D/step.sh"
  BODY="$2" GITHUB_ACTION_PATH="$ACTIONS/test-image" SEED=true IMAGE='' TAG=cockpit-tests:t1 WEEK=2026-W48 \
    TAG_REF="$REGISTRY/$REPO:t1-2026-W48" bash -e -o pipefail "$D/step.sh"
}

REPO=kblab-ci/dotfiles/test-image
digest() { printf 'sha256:%s' "$(printf '%s' "$1" | sha256sum | cut -d' ' -f1)"; }

@test "a test image push refused on a tag the registry holds is a seed, and its ref is the digest the registry kept" {
  serve
  # Nothing there yet: the lookup sends the seed on to build.
  run seed_step reg ''
  assert_success
  assert_output --partial '::warning::registry has no '
  run grep -c '^pulled=' "$GITHUB_OUTPUT"
  assert_output 0
  run seed_step push first
  assert_success
  assert_equal "$(grep '^ref=' "$GITHUB_OUTPUT")" "ref=$REGISTRY/$REPO@$(digest first)"
  # Another run's build of the same tag is refused; the ref is the first one's, not its own.
  : >"$GITHUB_OUTPUT"
  run seed_step push second
  assert_success
  assert_output --partial 'error: 403'
  assert_output --partial 'the registry holds the tag'
  assert_equal "$(cat "$GITHUB_OUTPUT")" "$(printf '%s\n' "ref=$REGISTRY/$REPO@$(digest first)" pushed=true)"
  # A later seed finds it, by the same digest.
  : >"$GITHUB_OUTPUT"
  run seed_step reg ''
  assert_success
  assert_line "$REGISTRY/$REPO:t1-2026-W48 is $REGISTRY/$REPO@$(digest first)"
  run grep -xF -e "ref=$REGISTRY/$REPO@$(digest first)" -e pulled=true "$GITHUB_OUTPUT"
  assert_equal "${#lines[@]}" 2
  # Negative control: refused with no tag there, the seed fails and gives no ref.
  serve closed
  : >"$GITHUB_OUTPUT"
  run seed_step push first
  assert_failure 1
  assert_output --partial '::error::the registry gives no digest for '
  assert_equal "$(cat "$GITHUB_OUTPUT")" ''
}

@test "a digest read that gets no answer once is read again, so a good push stays a seed" {
  serve flaky
  run seed_step push first
  assert_success
  assert_equal "$(grep '^ref=' "$GITHUB_OUTPUT")" "ref=$REGISTRY/$REPO@$(digest first)"
}

@test "a cargo cache save refused on a tag the registry holds is a save" {
  echo binary >"$D/ws/a/notes"
  export KEY=k RESTORE_KEYS='' CACHE_PATHS=a/notes GITHUB_WORKSPACE="$D/ws"
  # One clock, so both saves write one tag.
  printf '#!/bin/sh\necho 20270102T000000Z\n' >"$D/bin/date"
  chmod +x "$D/bin/date"
  serve
  for _ in first second; do
    run "$ACTIONS/cargo-cache/cargo-cache.sh" save
    assert_success
    assert_output --partial 'cargo cache: pushed '
  done
  # Negative control: refused with no tag there, the save fails on the refusal.
  serve closed
  run "$ACTIONS/cargo-cache/cargo-cache.sh" save
  assert_failure 1
  assert_line --regexp '^::error::cargo cache: pushing .*error: 403'
}

# load_faults <wf>: each step that loads the test image on a pool pod without the ref its seed step gave
load_faults() {
  python3 -I -c 'import re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
fmt, args = re.search(r"format\(\x27(.*?)\x27, (.*)\) \}\}", jobs["image"]["outputs"]["refs"]).groups()
args = args.split(", ")
refs = {k: args[int(i)] for k, i in re.findall(r"\x22([^\x22]+)\x22:\x22\{(\d+)\}\x22", fmt)}
for s in jobs["image"]["steps"]:
    kind = s.get("env", {}).get("TEST_IMAGE_KIND")
    if s.get("uses") != "./.github/actions/test-image" or s["id"] == "fix-image":
        continue
    key = s["with"].get("tmux", "3.8") if kind == "full" else kind
    if refs.get(key) != "steps.%s.outputs.ref" % s["id"]:
        print("refs:", key)
want = {"ui": "[matrix.tmux]", "queue-bin-base": ".rust", "fail-before": "[needs.image.outputs.fail-before-kind]"}
for name, job in jobs.items():
    if name == "image" or str(job.get("runs-on")).startswith("ubuntu-"):
        continue
    for s in job.get("steps", []):
        if s.get("uses") == "./.github/actions/test-image":
            if name not in want or s["with"].get("image") != "${{ fromJSON(needs.image.outputs.refs)%s }}" % want[name]:
                print(name)' "$1"
}

@test "a pool job that loads the test image gets the ref its seed step gave, and the action takes no tag" {
  run load_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: a load with no ref, and a stage mapped to another's.
  sed '/^          image: .*refs)\.rust/d' "$WF" >"$D/noref.yml"
  run load_faults "$D/noref.yml"
  assert_output queue-bin-base
  sed '/^      refs: /s/steps\.rust\.outputs/steps.editors.outputs/' "$WF" >"$D/swapped.yml"
  run load_faults "$D/swapped.yml"
  assert_output 'refs: rust'
  serve
  seed_step reg '' >/dev/null  # writes step.sh
  for image in '' "$REGISTRY/$REPO:t1-2026-W48"; do
    run env SEED=false IMAGE="$image" TAG=cockpit-tests:t1 WEEK=2026-W48 bash -e -o pipefail "$D/step.sh"
    assert_failure 1
    assert_output --partial 'not a ref by digest'
  done
}
