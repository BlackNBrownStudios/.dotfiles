#!/usr/bin/env bats
# What the fleet fronts build from (ar-8489, ar-9054): .github/actions/fleet-bin/fleet-bin.sh inputs is
# the one list. queue-bin keys its registry copy on it, and picks reads it to decide whether a fix's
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
pick = next(s for s in jobs["picks"]["steps"] if s.get("id") == "jobs")
if "FRONT_INPUTS" in pick.get("env", {}):
    print("picks keeps its own FRONT_INPUTS list")
if ".github/actions/fleet-bin/fleet-bin.sh inputs" not in pick["run"]:
    print("picks does not read fleet-bin.sh inputs")
steps = jobs["queue-bin"]["steps"]
key = next((s for s in steps if s.get("id") == "key"), {}).get("run", "")
for m in ("key", "fronts"):
    if f".github/actions/fleet-bin/fleet-bin.sh {m}" not in key:
        print(f"queue-bin's key step does not run fleet-bin.sh {m}")
cache = [s for s in steps if s.get("uses") == "./.github/actions/cargo-cache" and s.get("with", {}).get("name") == "fleet-bin"]
if [s.get("with", {}).get("mode", "restore") for s in cache] != ["restore", "save"]:
    print("queue-bin does not restore then save fleet-bin through cargo-cache")
for s in cache:
    w = s["with"]
    want = "save" if w.get("mode") == "save" else "key"
    if w.get("key") != "${{ steps.key.outputs.%s }}" % want or w.get("paths") != "${{ steps.key.outputs.paths }}":
        print(f"queue-bin's {w.get('mode', 'restore')} is not keyed by the key step: {w}")
PY
}

@test "picks and queue-bin read what the fronts build from off fleet-bin.sh, no copy (ar-8489, ar-9054)" {
  run wiring "$WF"
  assert_success
  assert_output ''
  # Negative controls: picks back on a list of its own, and the save keyed by hand.
  sed 's#\$(\.github/actions/fleet-bin/fleet-bin\.sh inputs)#".local/src/fleet"#' "$WF" >"$BATS_TEST_TMPDIR/pick.yml"
  run wiring "$BATS_TEST_TMPDIR/pick.yml"
  assert_output --partial 'picks does not read fleet-bin.sh inputs'
  awk '/name: Save the front binaries/ { s = 1 } s && /key: \$\{\{ steps.key.outputs.save \}\}/ { sub(/steps.key.outputs.save/, "github.sha"); s = 0 } 1' "$WF" >"$BATS_TEST_TMPDIR/save.yml"
  run wiring "$BATS_TEST_TMPDIR/save.yml"
  assert_output --partial "queue-bin's save is not keyed by the key step"
}

# outside_inputs <fleet-bin.sh> <rust-inputs>: each path tests/rust-inputs.txt lists for the fronts'
# crates that fleet-bin.sh inputs does not cover, one a line. An input covers itself and, as a folder,
# everything under it. That file is the one list of a crate's outside inputs (integ/tree_scans.bats
# holds it to the sources). A tests/ fixture reaches a test alone, never the build.
outside_inputs() {
  python3 -I - "$2" <<<"$("$1" inputs)" 3<&0 <<'PY'
import os, sys
inputs = os.fdopen(3).read().split()
crates = (".local/src/agent-core", ".local/src/project-map", ".local/src/fleet")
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
  sed 's# \.config/agent-panel # #' "$FB" >"$BATS_TEST_TMPDIR/fleet-bin.sh"
  chmod +x "$BATS_TEST_TMPDIR/fleet-bin.sh"
  run outside_inputs "$BATS_TEST_TMPDIR/fleet-bin.sh" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_line '.config/agent-panel/edit-tools.conf'
  assert_line '.config/agent-panel/time-use.conf'
}

# fronts_named <wf> <action> <fleet-bin.sh>: queue-bin's uploaded binaries (fleet-bin.sh fronts, by
# its key step's output), queue-bin-base's uploaded and --version-checked ones (its match step reads
# fleet-bin.sh fronts and the upload takes what that step copied), the action's chmod list and
# fleet-bin.sh fronts, each sorted on one line
fronts_named() {
  python3 -I - "$1" "$2" <<<"$("$3" fronts)" 3<&0 <<'PY'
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
    s = next(s for s in jobs[job]["steps"] if str(s.get("uses", "")).startswith("actions/upload-artifact"))
    path = s["with"]["path"].strip()
    if path == "${{ steps.key.outputs.paths }}":
        return fronts
    if path == "${{ steps.match.outputs.paths }}":
        return checked
    return sorted(l.strip().rsplit("/", 1)[-1] for l in path.splitlines() if l.strip())
chmod = next(s for s in yaml.safe_load(open(sys.argv[2]))["runs"]["steps"] if "chmod" in s.get("run", ""))["run"]
print(" ".join(up("queue-bin")) or "none")
print(" ".join(up("queue-bin-base")) or "none")
print(" ".join(checked) or "none")
print(" ".join(sorted(re.findall(r'"\$DIR/([^"]+)"', chmod))) or "none")
print(" ".join(fronts) or "none")
PY
}

@test "queue-bin, queue-bin-base, the action's chmod and fleet-bin.sh name the same fronts (ar-9635)" {
  run fronts_named "$WF" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$FB"
  assert_success
  [ "${#lines[@]}" -eq 5 ] || fail "want five lists: $output"
  [ "${lines[0]}" = "${lines[1]}" ] || fail "queue-bin-base uploads other fronts than queue-bin: $output"
  [ "${lines[0]}" = "${lines[2]}" ] || fail "queue-bin-base checks other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[3]}" ] || fail "the action's chmod names other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[4]}" ] || fail "fleet-bin.sh fronts (the registry copy) names other fronts than queue-bin uploads: $output"
  # Negative controls: the base's match step on a hand list, and a front dropped from fleet-bin.sh, are seen.
  sed 's#fronts=\$(\.github/actions/fleet-bin/fleet-bin\.sh fronts)#fronts="agent-queue"#' "$WF" >"$BATS_TEST_TMPDIR/drop.yml"
  run fronts_named "$BATS_TEST_TMPDIR/drop.yml" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$FB"
  [ "${lines[0]}" != "${lines[2]}" ] || fail "a match step off fleet-bin.sh went unseen: $output"
  sed 's# fleet-forge\([ ;]\)#\1#' "$FB" >"$BATS_TEST_TMPDIR/fleet-bin.sh"
  chmod +x "$BATS_TEST_TMPDIR/fleet-bin.sh"
  run fronts_named "$WF" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$BATS_TEST_TMPDIR/fleet-bin.sh"
  [ "${lines[0]}" != "${lines[3]}" ] || fail "a front dropped from fleet-bin.sh went unseen: $output"
}

# front_routes <wf> <action>: one line per way a run's jobs miss the fleet fronts, or a pool pod uploads them
# over the home WAN (ar-11352). It evaluates the steps' own `if` lines for a run on the pool with the LAN
# registry, one with no registry, and a fork's, each with and without hosted shards.
front_routes() {
  python3 -I - "$1" "$2" <<'PY'
import re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
action = yaml.safe_load(open(sys.argv[2]))["runs"]["steps"]

def ev(expr, ctx):
    e = re.sub(r"^\$\{\{|\}\}$", "", str(expr).strip()).replace("!cancelled()", "True")
    e = re.sub(r"'[^']*'|[a-z][\w-]*(?:\.[\w-]+)+", lambda m: m[0] if m[0][0] == "'" else repr(ctx[m[0]]), e)
    return bool(eval(e.replace("&&", " and ").replace("||", " or ")))

def step(job, uses, mode=None):
    return next(s for s in jobs[job]["steps"] if str(s.get("uses", "")).startswith(uses) and (mode is None or s["with"].get("mode") == mode))

LAN = "runner.environment == 'self-hosted' && vars.CI_REGISTRY != '' && secrets.CI_REGISTRY_PASSWORD != ''"  # cargo-cache's own condition
fetch = next((s for s in action if "fetch" in s.get("run", "")), {"if": "False"})
download = next(s for s in action if "artifact-download" in str(s.get("uses", "")))
for where, pool, reg in (("pool with the registry", True, "host:1"), ("pool with no registry", True, ""), ("fork", False, "")):
    env = {True: "self-hosted", False: "github-hosted"}
    lan = str(ev(jobs["image"]["outputs"].get("lan", LAN), {"runner.environment": env[pool], "vars.CI_REGISTRY": reg, "secrets.CI_REGISTRY_PASSWORD": reg})).lower()
    for hosted in ("0", "3"):
        for event in ("pull_request", "merge_group"):
            at = f"{where}, {hosted} hosted shards, {event}"
            base = {"needs.image.result": "success", "needs.weights.result": "success", "needs.image.outputs.lan": lan,
                    "needs.weights.outputs.hosted": hosted, "steps.bin.outputs.cache-hit": "", "github.event_name": event, "github.ref": "refs/x"}
            saved = uploads = 0
            for job, on_pool in (("queue-bin", pool), ("queue-bin-hosted", False)):
                ctx = {**base, "runner.environment": env[on_pool]}
                if job not in jobs or not ev(jobs[job]["if"], ctx):
                    continue
                if ev(step(job, "actions/upload-artifact").get("if", "True"), ctx):
                    uploads += 1
                    if on_pool and lan == "true":
                        print(f"{at}: {job} uploads from the pool")
                saved += on_pool and lan == "true" and ev(step(job, "./.github/actions/cargo-cache", "save").get("if", "True"), ctx)
            if uploads > 1:
                print(f"{at}: two jobs upload fleet-bin")
            for on_pool in [pool] + ([False] if hosted != "0" else []):
                ctx = {"inputs.name": "fleet-bin", "runner.environment": env[on_pool], "inputs.registry": reg, "inputs.registry-password": reg}
                lan_step = ev(fetch["if"], ctx)
                if ev(download.get("if", "True"), {"steps.lan.outcome": "success" if lan_step else "skipped"}) == lan_step:
                    print(f"{at}: the action reads both copies or neither")
                if lan_step and not on_pool:
                    print(f"{at}: a hosted runner reads the LAN registry")
                if not (saved if lan_step else uploads):
                    print(f"{at}: a {env[on_pool]} job reads a copy no job made")
for j in ("fast", "fast-again", "gate"):
    if "queue-bin-hosted" not in jobs[j]["needs"]:
        print(f"{j} does not wait on queue-bin-hosted")
PY
}

@test "a pool job reads the run's fronts from the LAN registry and a hosted one an artifact no pool pod uploaded (ar-11352)" {
  local act="$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" t="$BATS_TEST_TMPDIR"
  run front_routes "$WF" "$act"
  assert_success
  assert_output ''
  # Negative controls: the upload before the fix, on every run.
  sed "/^        if: needs.image.outputs.lan != 'true' || runner.environment == 'github-hosted'\$/d" "$WF" >"$t/upload.yml"
  run front_routes "$t/upload.yml" "$act"
  assert_line 'pool with the registry, 0 hosted shards, pull_request: queue-bin uploads from the pool'
  # The save before the fix, which skipped a pull request, whose pool jobs then find no copy.
  sed "s/^\(        if: steps.bin.outputs.cache-hit != 'true'\) && (needs.image.outputs.lan .*/\1 \&\& github.event_name != 'pull_request'/" "$WF" >"$t/save.yml"
  run front_routes "$t/save.yml" "$act"
  assert_line 'pool with the registry, 3 hosted shards, pull_request: a self-hosted job reads a copy no job made'
  refute_output --partial merge_group
  # No hosted twin on a run with hosted shards.
  sed "s/ && needs.weights.outputs.hosted != '0' }}\$/ \&\& needs.weights.outputs.hosted == '0' }}/" "$WF" >"$t/twin.yml"
  run front_routes "$t/twin.yml" "$act"
  assert_line 'pool with the registry, 3 hosted shards, pull_request: a github-hosted job reads a copy no job made'
  # An action that sends a hosted shard to the registry.
  sed "s/ && runner.environment == 'self-hosted'//" "$act" >"$t/action.yml"
  run front_routes "$WF" "$t/action.yml"
  assert_line 'pool with the registry, 3 hosted shards, pull_request: a hosted runner reads the LAN registry'
}

# saved_as <event> <ref>: the save key queue-bin's key step writes there, over a fleet-bin.sh whose key is K
saved_as() {
  local d="$BATS_TEST_TMPDIR/keys"
  mkdir -p "$d/.github/actions/fleet-bin"
  printf '#!/bin/sh\necho K\n' >"$d/.github/actions/fleet-bin/fleet-bin.sh"
  chmod +x "$d/.github/actions/fleet-bin/fleet-bin.sh"
  python3 -I -c 'import sys, yaml
print(next(s for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin"]["steps"] if s.get("id") == "key")["run"])' "$WF" >"$d/step.sh"
  : >"$d/out"
  (cd "$d" && GITHUB_EVENT_NAME=$1 GITHUB_REF=$2 GITHUB_RUN_ID=7 GITHUB_OUTPUT="$d/out" bash -e step.sh) || return 1
  sed -n 's/^save=//p' "$d/out"
}

@test "only merge_group and main save the fronts under the key other runs read, and the run's pool jobs fetch the key it saved (ar-11352)" {
  local c
  for c in 'pull_request refs/pull/9/merge K-run-7' 'workflow_dispatch refs/heads/x K-run-7' \
    'merge_group refs/heads/gh-readonly-queue/main/pr-9-a K' 'schedule refs/heads/main K' 'workflow_dispatch refs/heads/main K'; do
    read -r event ref want <<<"$c"
    run saved_as "$event" "$ref"
    assert_success
    assert_output "$want"
  done
  # Every caller of the action passes the key queue-bin says its fronts are under.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
print(jobs["queue-bin"]["outputs"]["fronts"])
for j, v in jobs.items():
    for s in v.get("steps", []):
        if s.get("uses") == "./.github/actions/queue-bin":
            print(j, s.get("with", {}).get("key"), "queue-bin" in v["needs"])' "$WF"
  assert_line --index 0 "\${{ steps.bin.outputs.cache-hit == 'true' && steps.key.outputs.key || steps.key.outputs.save }}"
  [ "${#lines[@]}" -ge 6 ] || fail "want five callers: $output"
  [ "$(grep -c ' ${{ needs.queue-bin.outputs.fronts }} True$' <<<"$output")" -eq $((${#lines[@]} - 1)) ] || fail "a caller passes no key: $output"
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
  mkdir -p "$d/.github/actions/fleet-bin" "$d/tests" "$d/base/.local/src/fleet"
  cp "$FB" "$d/.github/actions/fleet-bin/fleet-bin.sh"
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
  local d="$BATS_TEST_TMPDIR/co" rel=.local/src/fleet/target/release b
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
  base_step "$WF" warn | sed 's/\${{ steps\.\([a-z]*\)\.outcome }}/\1-out/g' >"$BATS_TEST_TMPDIR/warn.sh"
  run bash -e "$BATS_TEST_TMPDIR/warn.sh"
  assert_success
  assert_output "::warning::queue-bin-base did not copy: $("$FB" fronts | sed 's#.*/##' | paste -sd' ') (build build-out, match match-out)"
}

# base_cache <wf>: one line per way queue-bin-base fails to reuse the base tip's fleet-bin cache (ar-10062)
base_cache() {
  python3 -I - "$1" <<'PY'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin-base"]["steps"]
by = {s.get("id"): s for s in steps if s.get("id")}
key = by.get("key", {}).get("run", "")
if ".github/actions/fleet-bin/fleet-bin.sh base-key HEAD^1" not in key:
    print("the key step does not key the base tip with the base's own fleet-bin.sh (key HEAD^1)")
if "key=$(" not in key or 'echo "key=$key"' not in key:
    print("the key step echoes the key from inside a substitution, which hides a failure")
order = [s.get("id") for s in steps if s.get("id") in ("key", "bin", "build", "match")]
if order != ["key", "bin", "build", "match"]:
    print(f"the steps run out of order: {order}")
if bin_ := by.get("bin", {}):
    if bin_.get("continue-on-error"):
        print("the restore may fail without failing the job")
if ".github/actions/fleet-bin/fleet-bin.sh fronts" not in key:
    print("the key step does not list the fronts as the cache paths")
bin_ = by.get("bin", {})
w = bin_.get("with", {})
if bin_.get("uses") != "./.github/actions/cargo-cache" or w.get("name") != "fleet-bin" or w.get("mode", "restore") != "restore":
    print("no restore of the fleet-bin cache through cargo-cache")
if w.get("key") != "${{ steps.key.outputs.key }}" or w.get("paths") != "${{ steps.key.outputs.paths }}":
    print(f"the restore is not keyed by the key step: {w}")
if str(by.get("build", {}).get("if")) != "steps.bin.outputs.cache-hit != 'true'":
    print("the build does not skip on a cache hit")
if str(by.get("match", {}).get("if")) != "steps.build.outcome == 'success' || steps.bin.outputs.cache-hit == 'true'":
    print("the match step does not run on a cache hit or a cold build, and only then")
PY
}

@test "queue-bin-base restores the base tip's fleet-bin cache and builds cold only on a miss (ar-10062)" {
  run base_cache "$WF"
  assert_success
  assert_output ''
  # Negative controls: keyed by this run's tree (the PR's fronts for the base), the build always on, a hit never matched.
  sed 's#fleet-bin\.sh base-key HEAD^1#fleet-bin.sh key HEAD^1#' "$WF" >"$BATS_TEST_TMPDIR/k.yml"
  run base_cache "$BATS_TEST_TMPDIR/k.yml"
  assert_output --partial 'the key step does not key the base tip with the base'"'"'s own'
  python3 -I - "$WF" >"$BATS_TEST_TMPDIR/b.yml" <<'PY'
import sys
s = open(sys.argv[1]).read()
s = s.replace("        if: steps.bin.outputs.cache-hit != 'true'\n        continue-on-error: true", "        continue-on-error: true", 1)
s = s.replace("if: steps.build.outcome == 'success' || steps.bin.outputs.cache-hit == 'true'", "if: steps.build.outcome == 'success'", 1)
print(s, end="")
PY
  run base_cache "$BATS_TEST_TMPDIR/b.yml"
  assert_output --partial 'the build does not skip on a cache hit'
  assert_output --partial 'the match step does not run on a cache hit or a cold build'
}
