#!/usr/bin/env bats
# What the fleet fronts build from (ar-8489, ar-9054): .github/actions/fleet-bin/fleet-bin.sh inputs is
# the one list. queue-bin-save keys the registry copy on it, and image reads it to decide whether a fix's
# fail-before job gets the merge base's own fronts (queue-bin-base) or this run's.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  FB="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh"
}

# wiring <wf>: one line per way tests.yml fails to read the fronts' list from fleet-bin.sh
wiring() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
pick = next(s for s in jobs["image"]["steps"] if s.get("id") == "fix")
if "FRONT_INPUTS" in pick.get("env", {}):
    print("image keeps its own FRONT_INPUTS list")
if ".github/actions/fleet-bin/fleet-bin.sh inputs" not in pick["run"]:
    print("image does not read fleet-bin.sh inputs")
steps = jobs["queue-bin-save"]["steps"]
key = next((s for s in steps if s.get("id") == "key"), {}).get("run", "")
for m in ("key", "fronts"):
    if f".github/actions/fleet-bin/fleet-bin.sh {m}" not in key:
        print(f"queue-bin-save's key step does not run fleet-bin.sh {m}")
cache = [s for s in steps if s.get("uses") == "./.github/actions/cargo-cache" and s.get("with", {}).get("name") == "fleet-bin"]
if [s.get("with", {}).get("mode", "restore") for s in cache] != ["restore", "save"]:
    print("queue-bin-save does not restore then save fleet-bin through cargo-cache")
for s in cache:
    w = s["with"]
    if w.get("key") != "${{ steps.key.outputs.key }}" or w.get("paths") != "${{ steps.key.outputs.paths }}":
        print(f"queue-bin-save's {w.get('mode', 'restore')} is not keyed by the key step: {w}")
PY
}

@test "image and queue-bin-save read what the fronts build from off fleet-bin.sh, no copy (ar-8489, ar-9054)" {
  run wiring "$WF"
  assert_success
  assert_output ''
  # Negative controls: image back on a list of its own, and the save keyed by hand.
  sed 's#\$(\.github/actions/fleet-bin/fleet-bin\.sh inputs)#".local/src/fleet"#' "$WF" >"$BATS_TEST_TMPDIR/pick.yml"
  run wiring "$BATS_TEST_TMPDIR/pick.yml"
  assert_output --partial 'image does not read fleet-bin.sh inputs'
  awk '/name: Save the front binaries/ { s = 1 } s && /key: \$\{\{ steps.key.outputs.key \}\}/ { sub(/steps.key.outputs.key/, "github.sha"); s = 0 } 1' "$WF" >"$BATS_TEST_TMPDIR/save.yml"
  run wiring "$BATS_TEST_TMPDIR/save.yml"
  assert_output --partial "queue-bin-save's save is not keyed by the key step"
}

# outside_inputs <fleet-bin.sh> <rust-inputs>: each path tests/rust-inputs.txt lists for the fronts'
# crates that fleet-bin.sh inputs does not cover, one a line. An input covers itself and, as a folder,
# everything under it. That file is the one list of a crate's outside inputs (integ/tree_scans.bats
# holds it to the sources). A tests/ fixture reaches a test alone, never the build.
outside_inputs() {
  python3 -I - "$2" <<<"$("$1" inputs)" 3<&0 <<'PY'
import os, sys
inputs = os.fdopen(3).read().split()
crates = (".local/src/agent-core", ".local/src/project-map", ".local/src/fleet-base", ".local/src/fleet")
out = set()
for line in open(sys.argv[1]):
    f = line.split()
    if len(f) < 2 or f[0] not in crates:
        continue
    p = f[1].rstrip("/")
    if p.startswith("tests/") or p == ".config/shared-hooks/project-name.sh" or any(p == i or p.startswith(i + "/") for i in inputs):
        continue
    out.add(p)
print("\n".join(sorted(out)))
PY
}

@test "every outside path the fronts' crates build from is in fleet-bin.sh inputs (ar-8489)" {
  run outside_inputs "$FB" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_success
  assert_output ''
  # Negative control: the confs' folder dropped from the list names each conf it covered.
  sed '\#^\.config/agent-panel$#d' "$FB" >"$BATS_TEST_TMPDIR/fleet-bin.sh"
  chmod +x "$BATS_TEST_TMPDIR/fleet-bin.sh"
  run outside_inputs "$BATS_TEST_TMPDIR/fleet-bin.sh" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_line '.config/agent-panel/edit-tools.conf'
  assert_line '.config/agent-panel/time-use.conf'
}

# fronts_named <wf> <fleet-bin.sh>: queue-bin's uploaded binaries (fleet-bin.sh fronts, by
# its fronts step's output), queue-bin-base's saved and --version-checked ones (its match step reads
# fleet-bin.sh fronts and the save takes what that step copied) and fleet-bin.sh fronts, each sorted on one line
fronts_named() {
  python3 -I - "$1" <<<"$("$2" fronts)" 3<&0 <<'PY'
import os, re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
fronts = sorted(p.rsplit("/", 1)[-1] for p in os.fdopen(3).read().split())
loop = next(s for s in jobs["queue-bin-base"]["steps"] if s.get("id") == "match")["run"]
if "fronts=$(.github/actions/fleet-bin/fleet-bin.sh fronts)" in loop:
    checked = fronts
else:
    m = re.search(r"for b in ([^;]+); do", loop)
    checked = sorted(m.group(1).split()) if m else []
def up(job):
    s = next(s for s in jobs[job]["steps"] if str(s.get("uses", "")).startswith("actions/upload-artifact")
             or s.get("with", {}).get("name") == "fleet-bin-base")
    path = s["with"].get("path", s["with"].get("paths")).strip()
    step = next((s for s in jobs[job]["steps"] if s.get("id") == "fronts"), {}).get("run", "")
    if path == "${{ steps.fronts.outputs.paths }}" and ".github/actions/fleet-bin/fleet-bin.sh fronts;" in step:
        return fronts
    if path == "${{ steps.match.outputs.paths }}":
        return checked
    return sorted(l.strip().rsplit("/", 1)[-1] for l in path.splitlines() if l.strip())
print(" ".join(up("queue-bin")) or "none")
print(" ".join(up("queue-bin-base")) or "none")
print(" ".join(checked) or "none")
print(" ".join(fronts) or "none")
PY
}

@test "queue-bin, queue-bin-base and fleet-bin.sh name the same fronts (ar-9635)" {
  run fronts_named "$WF" "$FB"
  assert_success
  [ "${#lines[@]}" -eq 4 ] || fail "want four lists: $output"
  [ "${lines[0]}" = "${lines[1]}" ] || fail "queue-bin-base saves other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[2]}" ] || fail "queue-bin-base checks other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[3]}" ] || fail "fleet-bin.sh fronts (the registry copy) names other fronts than queue-bin uploads: $output"
  # Negative control: the base's match step on a hand list is seen.
  sed 's#fronts=\$(\.github/actions/fleet-bin/fleet-bin\.sh fronts)#fronts="agent-queue"#' "$WF" >"$BATS_TEST_TMPDIR/drop.yml"
  run fronts_named "$BATS_TEST_TMPDIR/drop.yml" "$FB"
  [ "${lines[0]}" != "${lines[2]}" ] || fail "a match step off fleet-bin.sh went unseen: $output"
}

# An artifact drops the mode bits, so a file the action leaves without one is a front no job can run.
@test "the queue-bin action makes every downloaded file executable, whatever its name" {
  local d="$BATS_TEST_TMPDIR/fronts"
  mkdir -p "$d"
  touch "$d/agent-queue" "$d/a-front-added-later"
  chmod 644 "$d"/*
  python3 -I -c 'import sys, yaml
print(next(s for s in yaml.safe_load(open(sys.argv[1]))["runs"]["steps"] if "chmod" in s.get("run", ""))["run"])' \
    "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" >"$BATS_TEST_TMPDIR/mode.sh"
  DIR=$d run bash -e "$BATS_TEST_TMPDIR/mode.sh"
  assert_success
  run find "$d" -type f ! -perm -u+x
  assert_output ''
}

# base_step <wf> <id|warn>: the run of queue-bin-base's step with that id, or of the step that warns
# when the match step did not succeed
base_step() {
  python3 -I - "$1" "$2" <<'PY'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin-base"]["steps"]
if sys.argv[2] == "warn":
    s = next(s for s in steps if s.get("if") == "steps.match.outcome != 'success'")
else:
    s = next(s for s in steps if s.get("id") == sys.argv[2])
print(s["run"], end="")
PY
}

# fake_fronts <dir> <missing> <bad>: a checkout in dir with fleet-bin.sh, a base Cargo.toml naming every
# front, a tests/docker.sh that runs its command here, and each front built except <missing>, with
# <bad>'s --version failing
fake_fronts() {
  local d=$1 p b
  mkdir -p "$d/.github/actions/fleet-bin" "$d/tests" "$d/base/.local/src/fleet" "$d/.local/src/fleet"
  cp "$FB" "$d/.github/actions/fleet-bin/fleet-bin.sh"
  cp "$BATS_TEST_DIRNAME/../../.local/src/fleet/Cargo.toml" "$d/.local/src/fleet/"
  # fleet-bin.sh fronts reads the crate's Cargo.toml from HEAD, as on a runner's checkout.
  git init -q -b main "$d" && git -C "$d" add .github .local/src/fleet/Cargo.toml &&
    git -C "$d" -c user.email=t@t -c user.name=t commit -q -m fronts
  printf '#!/bin/sh\n[ "$1" = --run ] && shift\nexec "$@"\n' >"$d/tests/docker.sh"
  chmod +x "$d/tests/docker.sh"
  for p in $("$FB" fronts); do
    b=${p##*/}
    echo "name = \"$b\"" >>"$d/base/.local/src/fleet/Cargo.toml"
    [ "$b" = "$2" ] && continue
    mkdir -p "$d/${p%/*}"
    if [ "$b" = "$3" ]; then printf '#!/bin/sh\nexit 1\n' >"$d/$p"; else printf '#!/bin/sh\necho "$0 1.0"\n' >"$d/$p"; fi
    chmod +x "$d/$p"
  done
}

@test "queue-bin-base copies each front it can, and warns once naming every one it did not (ar-10175)" {
  local d="$BATS_TEST_TMPDIR/co" rel=.local/src/target/release b
  fake_fronts "$d" claude-acct fleet-bench
  base_step "$WF" match >"$BATS_TEST_TMPDIR/match.sh"
  cd "$d"
  GITHUB_OUTPUT="$d/out" run bash -e "$BATS_TEST_TMPDIR/match.sh"
  assert_success
  assert_line '::warning::queue-bin-base did not copy: claude-acct'
  assert_line "::warning::queue-bin-base copied, but --version refused the base's bash: fleet-bench"
  [ "$(grep -c '^::warning::' <<<"$output")" -eq 2 ] || fail "want one warning for each kind: $output"
  # A copy --version refused still goes up, as fail-before's crate_borrow runs its exec'd verbs.
  for b in agent-queue agent-ask fleet-bench fleet-sessions fleet-forge; do
    [ -x "base/$rel/$b" ] || fail "$b was not copied: $output"
    grep -qx "base/$rel/$b" out || fail "$b is not in the upload list: $(cat out)"
  done
  [ ! -e "base/$rel/claude-acct" ] || fail "claude-acct was left in the base"
  ! grep -q '/claude-acct$' out || fail "claude-acct is in the upload list: $(cat out)"
  # Every front copied: no warning, each on the upload list.
  rm -rf "$d"
  fake_fronts "$d" none none
  cd "$d"
  GITHUB_OUTPUT="$d/out" run bash -e "$BATS_TEST_TMPDIR/match.sh"
  assert_success
  refute_output --partial '::warning::'
  [ "$(grep -c "^base/$rel/" out)" -eq "$("$FB" fronts | wc -l)" ] || fail "want every front uploaded: $(cat out)"
  # A failed build: the warning step names every front.
  base_step "$WF" warn | sed 's/\${{ steps\.\([a-z]*\)\.[^}]* }}/\1-out/g' >"$BATS_TEST_TMPDIR/warn.sh"
  run bash -e "$BATS_TEST_TMPDIR/warn.sh"
  assert_success
  assert_output "::warning::queue-bin-base did not copy: $("$FB" fronts | sed 's#.*/##' | paste -sd' ') (built: build-out, match match-out)"
}

# ar-11447: continue-on-error hid a build cut at the step's guard, and fail-before's red then read as the PR's.
@test "queue-bin-base notes a base that does not build and stays green, with no continue-on-error to hide a cut" {
  local d="$BATS_TEST_TMPDIR/co" rc
  mkdir -p "$d/tests"
  base_step "$WF" build >"$BATS_TEST_TMPDIR/build.sh"
  cd "$d"
  for rc in 0 101; do
    printf '#!/bin/sh\nexit %s\n' "$rc" >tests/docker.sh
    chmod +x tests/docker.sh
    GITHUB_OUTPUT="$d/out.$rc" run bash -e "$BATS_TEST_TMPDIR/build.sh"
    assert_success
  done
  assert_equal "$(cat out.0)" built=true
  assert_equal "$(cat out.101)" built=false
  run python3 -I -c 'import sys, yaml
print([s.get("continue-on-error") for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin-base"]["steps"] if s.get("id") == "build"])' "$WF"
  assert_output '[None]'
}

# base_source <wf>: one line per way a fix that touches the fronts' inputs gets the base's fronts other
# than from the LAN registry when it holds them, and from queue-bin-base's cold build when not (ar-11348)
base_source() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
image, build, fail = jobs["image"], jobs["queue-bin-base"], jobs["fail-before"]
by = {s.get("id"): s for s in image["steps"] if s.get("id")}
core = by.get("core", {})
if 'fleet-bin.sh base-key HEAD^1' not in by.get("core-key", {}).get("run", ""):
    print("image does not key the base tip with the base's own fleet-bin.sh")
if core.get("uses") != "./.github/actions/cargo-cache" or core.get("with", {}).get("key") != "${{ steps.core-key.outputs.key }}":
    print("image does not look the base's key up in the registry")
if image["outputs"].get("fail-before-base-cached") != "${{ steps.core.outputs.cache-hit == 'true' && vars.CI_REGISTRY != '' && secrets.CI_REGISTRY_PASSWORD != '' }}":
    print("image does not say whether the registry holds the base's fronts")
if "needs.image.outputs.fail-before-base-cached != 'true'" not in build["if"]:
    print("queue-bin-base runs, and uploads over the WAN, when the registry holds the base's fronts")
if any("cargo-cache" in str(s.get("uses")) and s.get("with", {}).get("mode") != "save" for s in build["steps"]):
    print("queue-bin-base restores what image found missing")
hit = "needs.image.outputs.fail-before-base == 'true' && needs.image.outputs.fail-before-base-cached == 'true'"
own = "needs.image.outputs.fail-before-base != 'true'"
steps = fail["steps"]
at = lambda f: next((i for i, s in enumerate(steps) if f(s)), None)
tree = at(lambda s: s.get("run") == "git worktree add --detach base HEAD^1")
fetch = at(lambda s: s.get("uses") == "./base/.github/actions/fleet-bin")
art = at(lambda s: s.get("uses") == "./.github/actions/queue-bin")
built = at(lambda s: s.get("with", {}).get("name") == "fleet-bin-base")
if tree is None or fetch is None or tree > fetch:
    print("fail-before does not fetch the base's fronts with the base's own action")
else:
    if steps[tree].get("if") != hit or steps[fetch].get("if") != hit:
        print("the fetch does not run on exactly a registry hit")
    if steps[fetch].get("continue-on-error"):
        print("a failed fetch reads as a verdict without the fronts")
    if steps[fetch]["with"].get("path") != "base":
        print("the fetch fills another tree than FAIL_BEFORE_BASE_BUILD")
if art is None or steps[art].get("if") != own:
    print("the artifact download does not run on exactly the fixes that keep the base's fronts")
# queue-bin-base runs only on a miss, so its key is set on exactly the other fixes that touch the fronts.
if built is None or steps[built].get("if") != "needs.queue-bin-base.outputs.key != ''":
    print("the cold build's restore does not run on exactly a registry miss")
PY
}

@test "fail-before takes the base's fronts from the LAN registry, and queue-bin-base builds only on a miss (ar-11348)" {
  run base_source "$WF"
  assert_success
  assert_output ''
  # Negative controls: the build and its upload back on a hit, and a fetch whose failure is let through.
  sed "s# && needs.image.outputs.fail-before-base-cached != 'true' }}# }}#" "$WF" >"$BATS_TEST_TMPDIR/up.yml"
  run base_source "$BATS_TEST_TMPDIR/up.yml"
  assert_output 'queue-bin-base runs, and uploads over the WAN, when the registry holds the base'"'"'s fronts'
  sed 's#^        uses: \./base/.*#&\n        continue-on-error: true#' "$WF" >"$BATS_TEST_TMPDIR/quiet.yml"
  run base_source "$BATS_TEST_TMPDIR/quiet.yml"
  assert_output 'a failed fetch reads as a verdict without the fronts'
}
