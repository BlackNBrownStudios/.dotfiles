#!/usr/bin/env bats
# .github/workflows/tests.yml's gate job, the one check branch protection requires: its `needs`
# names every job but the ones that are not gates, and its step is red on any result but success.
# Also the one-toolchain rule: every job on the &pool runner (or &job-pod, which falls back to it), and
# no step installing a tool.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/ci_runs_on'
  load '../helpers/crate_embeds'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # gate is the aggregate. queue-guard runs on a merge queue run alone, so gate cannot need it (a
  # skip would read red); its failure skips the root jobs, and gate reads image skipped (guarded_roots). queue-bin-base feeds fail-before alone.
  NOT_GATES='gate queue-guard queue-bin-base'
}

# tier_needers <wf>: jobs besides gate whose needs name fast or ui, one a line. Reads the
# one-line forms (`needs: ui`, `needs: [ fast, ui ]`) and the block form (`needs:` then `- ui`).
tier_needers() {
  awk 'function tier(n) { if (job != "gate" && (n == "fast" || n == "ui")) print job }
    /^jobs:$/ { j = 1; next }
    !j { next }
    /^  [A-Za-z0-9_][A-Za-z0-9_-]*:$/ { job = substr($1, 1, length($1) - 1); block = 0; next }
    /^    needs:/ { l = $0; sub(/^    needs: */, "", l); block = (l == ""); gsub(/[][ ]/, "", l)
      n = split(l, a, ","); for (i = 1; i <= n; i++) tier(a[i]); next }
    block && /^      - / { tier($2); next }
    { block = 0 }' "$1" | sort -u
}

# A job that waits on fast or ui to draw their results is a second pool wait after the tiers end,
# and on main it held the run's concurrency group that long (ar-6266): gate draws them instead.
@test "no job but gate waits on the fast or ui tier" {
  run tier_needers "$WF"
  assert_success
  assert_output ''
  # Negative control: a standalone report job brought back is named.
  awk '/^  rust:$/ { print "  report:"; print "    needs: [fast, ui]"; print "    runs-on: *pool"; print "" } { print }' "$WF" >"$BATS_TEST_TMPDIR/report.yml"
  run tier_needers "$BATS_TEST_TMPDIR/report.yml"
  assert_line 'report'
  sed 's/^  rust:$/  late:\n    needs: ui\n&/' "$WF" >"$BATS_TEST_TMPDIR/late.yml"
  run tier_needers "$BATS_TEST_TMPDIR/late.yml"
  assert_line 'late'
  sed 's/^  rust:$/  padded:\n    needs: [ image, fast ]\n&/' "$WF" >"$BATS_TEST_TMPDIR/padded.yml"
  run tier_needers "$BATS_TEST_TMPDIR/padded.yml"
  assert_line 'padded'
  sed 's/^  rust:$/  listed:\n    needs:\n      - image\n      - ui\n&/' "$WF" >"$BATS_TEST_TMPDIR/listed.yml"
  run tier_needers "$BATS_TEST_TMPDIR/listed.yml"
  assert_line 'listed'
}

# jobs <wf>: every job id, one a line, sorted
jobs() { sed -nE '/^jobs:$/,$ s/^  ([A-Za-z0-9_][A-Za-z0-9_-]*):$/\1/p' "$1" | sort; }

# gate_needs <wf>: the gate job's needs, one a line, sorted
gate_needs() { sed -n '/^  gate:$/,/^  [a-z]/{s/^    needs: *\[\(.*\)\]$/\1/p}' "$1" | tr -d ' ' | tr ',' '\n' | sort; }

# missing <wf>: jobs that are neither in gate's needs nor named as not gates
missing() { comm -23 <(jobs "$1") <({ gate_needs "$1"; tr ' ' '\n' <<<"$NOT_GATES"; } | sort); }

# unknown <wf>: names in gate's needs that are not jobs (a renamed or deleted job)
unknown() { comm -13 <(jobs "$1") <(gate_needs "$1"); }

@test "the gate needs every job but the ones that are not gates" {
  [ -n "$(gate_needs "$WF")" ] || fail "no needs read from the gate job"
  run missing "$WF"
  assert_success
  assert_output ''
  # Negative control: a new job that nobody added to the gate is named.
  awk '/^  gate:$/ { print "  Newjob-2:"; print "    runs-on: ubuntu-24.04" } { print }' "$WF" >"$BATS_TEST_TMPDIR/new.yml"
  run missing "$BATS_TEST_TMPDIR/new.yml"
  assert_output 'Newjob-2'
}

@test "every job the gate needs exists" {
  run unknown "$WF"
  assert_success
  assert_output ''
  # Negative control: a renamed job leaves its old name in needs.
  sed 's/^  lint:$/  lints:/' "$WF" >"$BATS_TEST_TMPDIR/renamed.yml"
  run unknown "$BATS_TEST_TMPDIR/renamed.yml"
  assert_output 'lint'
}

# gate_verdict <event> <needs json>: the gate job's last step, run on those results
gate_verdict() {
  python3 -I -c 'import sys, yaml
print(yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"][-1]["run"])' "$WF" >"$BATS_TEST_TMPDIR/gate.sh"
  GITHUB_EVENT_NAME=$1 NEEDS=$2 bash -e "$BATS_TEST_TMPDIR/gate.sh"
}

@test "the gate step is green only when every needed job succeeded, but the fixed skips of a pull request" {
  local all pr ev fix bad
  all=$(gate_needs "$WF" | jq -Rn '[inputs | {(.): {result: "success", outputs: {}}}] | add')
  fix='.image.outputs["fail-before"] = "true"'
  pr=$(jq '.ui.result = "skipped" | .["queue-bin-save"].result = "skipped" | .["fail-before"].result = "skipped"' <<<"$all")
  run gate_verdict pull_request "$pr"
  assert_success
  run gate_verdict pull_request "$(jq "$fix"' | .["fail-before"].result = "success"' <<<"$pr")"
  assert_success
  # Off a pull request the ui tier must have run, and the fronts' save on the schedule, but not in the
  # merge queue, whose hosted run cannot reach the registry.
  run gate_verdict schedule "$(jq '.["fail-before"].result = "skipped"' <<<"$all")"
  assert_success
  run gate_verdict schedule "$(jq '.ui.result = "success"' <<<"$pr")"
  assert_failure
  run gate_verdict merge_group "$(jq '.ui.result = "success"' <<<"$pr")"
  assert_success
  for ev in merge_group schedule; do
    run gate_verdict "$ev" "$pr"
    assert_failure
  done
  # A fix whose check did not run is red, and so is any other job that skipped, failed or was cancelled.
  run gate_verdict pull_request "$(jq "$fix" <<<"$pr")"
  assert_failure
  for bad in '.fast.result = "skipped"' '.fast.result = "failure"' '.fast.result = "cancelled"' '.image.result = "skipped"' '.rust.result = "skipped"' '.lint.result = "skipped"'; do
    run gate_verdict pull_request "$(jq "$bad" <<<"$pr")"
    [ "$status" -ne 0 ] || fail "$bad passed the gate"
  done
  run gate_verdict pull_request '{}'
  assert_failure
}

# matrices <wf> <event>: "<job> <n jobs>" for each matrix a run of <event> starts, and "<job> computed" for one
# that reads another job's output, a variable or a step. ui is left out on a pull request, which never runs it.
matrices() {
  python3 -I - "$1" "$2" <<'EOF'
import json, re, sys, types, yaml
for name, job in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    m = (job.get("strategy") or {}).get("matrix")
    if m is None or (sys.argv[2] == "pull_request" and "github.event_name != 'pull_request'" in str(job.get("if"))):
        continue
    if re.search(r"\b(needs|vars|env|steps|inputs)\.", json.dumps(m)):
        print(name, "computed")
        continue
    (axis,) = m.values()
    if isinstance(axis, str):
        e = re.sub(r"^\$\{\{|\}\}$", "", axis.strip()).replace("&&", " and ").replace("||", " or ")
        axis = eval(e.strip(), {"fromJSON": json.loads, "github": types.SimpleNamespace(event_name=sys.argv[2])})
    print(name, len(axis))
EOF
}

@test "a merge queue run stops its other fast shards at the first red one, and every other run names every red" {
  run python3 -I - "$WF" <<'EOF'
import sys, types, yaml
v = yaml.safe_load(open(sys.argv[1]))["jobs"]["fast"]["strategy"]["fail-fast"]
for ev in ("merge_group", "pull_request", "schedule", "workflow_dispatch"):
    print(ev, eval(str(v).strip("${} "), {"github": types.SimpleNamespace(event_name=ev)}))
EOF
  assert_output "$(printf '%s\n' 'merge_group True' 'pull_request False' 'schedule False' 'workflow_dispatch False')"
}

# The picker, its weights and its runner router grew by about 120 commits a month and a wide pull request ran 67
# jobs. A pull request's list is written in the file, so it cannot grow with the change.
@test "a pull request runs one fixed job list: no matrix is computed, and the fast tier is three jobs" {
  run matrices "$WF" pull_request
  assert_success
  assert_output "$(printf '%s\n' 'fast 3' 'rust 2')"
  run matrices "$WF" merge_group
  assert_line 'fast 30'
  # Negative control: a matrix read from another job's output is named.
  sed '/^  fast:$/,/^    steps:/ s/^        shard: .*/        shard: ${{ fromJSON(needs.image.outputs.shards) }}/' "$WF" >"$BATS_TEST_TMPDIR/computed.yml"
  run matrices "$BATS_TEST_TMPDIR/computed.yml" pull_request
  assert_line 'fast computed'
}

# shard_files <event> <shard>: the files the fast job's step gives that shard, run in the current directory. Each is
# named from tests/, where make runs: named from the root, all 30 shards of run 52372271891 found no file (#7129).
shard_files() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["fast"]["steps"]
print(next(s for s in steps if s.get("name") == "The shard'"'"'s files")["run"])' "$WF" >"$BATS_TEST_TMPDIR/files.sh"
  GITHUB_EVENT_NAME=$1 SHARD=$2 GITHUB_ENV=/dev/null RUNNER_TEMP=$BATS_TEST_TMPDIR bash -e "$BATS_TEST_TMPDIR/files.sh"
}

@test "the merge queue's fast shards run every unit and integ file once, and a pull request's run the broad set and the files it edits" {
  local shards s
  cd "$BATS_TEST_DIRNAME/../.."
  shards=$(sed -nE "s/^        shard: .*\|\| '(.*)'\) \}\}$/\1/p" "$WF" | jq -r '.[]')
  [ "$(grep -c . <<<"$shards")" -eq 30 ] || fail "not the 30 shards: $shards"
  while read -r s; do shard_files merge_group "$s"; done <<<"$shards" | sort >"$BATS_TEST_TMPDIR/dealt"
  run diff "$BATS_TEST_TMPDIR/dealt" <(git ls-files 'tests/unit/*.bats' 'tests/integ/*.bats' | sed 's#^tests/##' | sort)
  assert_success
  # A pull request, in a repo of its own: one file edited, one deleted, one left alone.
  git init -q "$BATS_TEST_TMPDIR/r" && cd "$BATS_TEST_TMPDIR/r"
  git config user.email t@t && git config user.name t
  mkdir -p tests/unit/sub tests/integ
  cp "$BATS_TEST_DIRNAME/../pr-files.sh" tests/
  # tests/pins.txt: lib/x.sh changes, so its pinned dir and integ file run but not its !unit/quiet; lib/y.sh does not, so unit/quiet does not.
  mkdir -p tests/unit/pinned lib web/sub
  printf '# why\nunit/broad.bats   # reads the tree\ninteg/tree.bats\n' >tests/broad.txt
  printf '# why\nlib/x.sh  unit/pinned/ integ/pin.bats !unit/quiet.bats   # pins its calls\nlib/y.sh  unit/quiet.bats\nweb/  unit/web.bats\n' >tests/pins.txt
  for s in unit/broad unit/sub/edited unit/gone unit/quiet unit/pinned/a unit/web integ/tree integ/pin; do echo 1 >"tests/$s.bats"; done
  echo 1 >lib/x.sh && echo 1 >lib/y.sh && echo 1 >web/sub/a.js
  git add -A && git commit -qm base
  echo 2 >tests/unit/sub/edited.bats && echo 2 >lib/x.sh && echo 2 >web/sub/a.js && git rm -q tests/unit/gone.bats && git commit -qam change
  # Its unit files are dealt over two jobs: one ran the 55 slow files #7109 edits past its 10-minute guard, no test red.
  run shard_files pull_request 'unit 1/2'
  assert_success
  assert_output "unit/broad.bats"$'\n'"unit/sub/edited.bats"
  run shard_files pull_request 'unit 2/2'
  assert_success
  assert_output unit/pinned/a.bats$'\n'unit/web.bats
  run shard_files pull_request 'integ 1/1'
  assert_output "integ/pin.bats"$'\n'"integ/tree.bats"
}

# A pin that names a path or a test that is gone runs nothing and says nothing, so each must exist (ar-11991).
@test "every tests/pins.txt path and target exists" {
  local path t bad=''
  cd "$BATS_TEST_DIRNAME/../.."
  while read -r path rest; do
    [ -n "$path" ] || continue
    git ls-files --error-unmatch -- "$path" >/dev/null 2>&1 || bad+=" path:$path"
    [ -n "$rest" ] || bad+=" no-target:$path"
    for t in $rest; do
      t=${t#!}
      case $t in
        @notes) ;;
        */) [ -n "$(git ls-files -- "tests/${t}*.bats")" ] || bad+=" dir:$t" ;;
        *) [ -f "tests/$t" ] || bad+=" file:$t" ;;
      esac
    done
  done < <(sed 's/[[:space:]]*#.*//' tests/pins.txt)
  [ -z "$bad" ] || fail "stale pins:$bad"
}

# A dotfiles-autopull change ran none of its integ files on its pull request, only in the merge queue (ar-12621).
@test "a pull request that changes dotfiles-autopull runs its integ files" {
  local real=$BATS_TEST_DIRNAME/../.. auto='integ/dotfiles_autopull.bats integ/dotfiles_autopull_ci_bins.bats integ/dotfiles_autopull_give_way.bats integ/dotfiles_autopull_part2.bats integ/dotfiles_autopull_units.bats' t
  git init -q "$BATS_TEST_TMPDIR/r" && cd "$BATS_TEST_TMPDIR/r"
  git config user.email t@t && git config user.name t
  mkdir -p tests/integ .local/bin .local/src/dotfiles-autopull/lib
  cp "$real/tests/pr-files.sh" "$real/tests/pins.txt" tests/ && : >tests/broad.txt
  for t in $auto integ/dotfiles_drift.bats; do echo 1 >"tests/$t"; done
  echo 1 >.local/bin/dotfiles-autopull && echo 1 >.local/src/dotfiles-autopull/lib/served.sh
  git add -A && git commit -qm base
  echo 2 >.local/src/dotfiles-autopull/lib/served.sh && git commit -qam lib
  run tests/pr-files.sh integ HEAD~1
  assert_success
  assert_output "$(printf '%s\n' $auto | sort)"
  echo 2 >.local/bin/dotfiles-autopull && git commit -qam bin
  run tests/pr-files.sh integ HEAD~1
  assert_output "$(printf '%s\n' $auto integ/dotfiles_drift.bats | sort)"
}

# A new test that names a pinned path (sources a pinned lib, runs a pinned bin) and is not pinned to it would run
# only in the merge queue, as agent_land did for #7249 (ar-11991): every fast-tier file naming a pinned
# path's basename as a word in its code is one of its targets, or a `!` one that only stubs it. A test that reaches it only through a helper is listed by hand.
@test "every fast-tier file that names a pinned path is pinned to it" {
  local path rest t f re missing=''
  cd "$BATS_TEST_DIRNAME/../.."
  while read -r path rest; do
    [ -n "$path" ] || continue
    # A <dir>/ key has no basename to name; its targets are listed by hand. An @notes key is a file the notes
    # binary embeds, pinned for that, not for the tests that name it.
    case $path in */) continue ;; esac
    [ "$rest" != @notes ] || continue
    re="^[^#]*(^|[^A-Za-z0-9._-])$(sed 's/[.]/[.]/g' <<<"${path##*/}")(\$|[^A-Za-z0-9._-])"
    while read -r f; do
      [ -n "$f" ] || continue
      for t in $rest; do
        t=${t#!}
        case "${f#tests/}" in "$t" | "$t"*) continue 2 ;; esac
      done
      missing+=" $path:$f"
    done < <(git grep -lE "$re" -- 'tests/unit/*.bats' 'tests/integ/*.bats')
  done < <(sed 's/[[:space:]]*#.*//' tests/pins.txt)
  [ -z "$missing" ] || fail "fast-tier files that name a pinned path, not in tests/pins.txt:$missing"
}

# rust_parts <wf> <event>: what each part of the rust job does on <event>, one a line: "<part>: <what its Rust gate
# step hands tests/docker.sh after the crates> [<step that runs in it>...]", with each later step that reads the
# part. The expressions are the workflow's own, read as Python (&&, || and == mean the same on these strings).
rust_parts() {
  python3 -I - "$1" "$2" <<'EOF'
import json, os, re, subprocess, sys, tempfile, types, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["rust"]
def ev(expr, part=None):
    e = re.sub(r"^\$\{\{|\}\}$", "", str(expr).strip()).replace("&&", " and ").replace("||", " or ")
    e = e.replace("!cancelled()", "True").replace("steps.cargo.outputs.cache-hit", "'false'").replace("steps.cargo.outcome", "'success'")
    return eval(e.strip(), {"fromJSON": json.loads, "matrix": types.SimpleNamespace(part=part), "github": types.SimpleNamespace(event_name=sys.argv[2])})
steps = {s.get("name"): s for s in job["steps"]}
gate = steps["Rust gate"]
for part in ev(job["strategy"]["matrix"]["part"]) if "strategy" in job else ["one"]:
    with tempfile.TemporaryDirectory() as d:
        os.mkdir(d + "/tests")
        with open(d + "/tests/docker.sh", "w") as f:
            f.write('#!/bin/bash\nshift 2; echo "${*:-everything}"\n')
        os.chmod(d + "/tests/docker.sh", 0o755)
        open(d + "/crates", "w").write("a\nb\n")
        env = {"PATH": os.environ["PATH"], "RUNNER_TEMP": d, **{k: ev(v, part) for k, v in gate.get("env", {}).items()}}
        does = subprocess.run(["bash", "-ec", gate["run"]], cwd=d, env=env, capture_output=True, text=True, check=True).stdout.strip()
    also = [n for n in ("Phone render harness", "Tilecast schema", "Save cargo") if ev(steps[n].get("if", "True"), part)]
    print(f"{part}: {does}" + "".join(f" [{n}]" for n in also))
EOF
}

# #6691 put every crate on one target/, so clippy of each member waited for the tests in one pod: p90 12 min of a
# 9.5 min budget (ar-10888). Clippy stays on every pull request: a lint only main checked reached main red.
@test "a pull request's rust job tests and lints in two parts at once, and main's one part does both and saves the cache (ar-10888)" {
  local ev tests='tests: CLIPPY=0 [Phone render harness] [Tilecast schema]'
  run rust_parts "$WF" pull_request
  assert_success
  assert_output "$tests"$'\n''lint: RUST_TESTS=0'
  # Off a pull request clippy takes each crate alone: the shared run hides a feature only another crate turns on.
  run rust_parts "$WF" merge_group
  assert_success
  assert_output "$tests"$'\n''lint: RUST_TESTS=0 CLIPPY_PER_CRATE=1'
  # Only a part that builds for both saves: the other's dependencies would be missing from every later restore.
  for ev in schedule workflow_dispatch; do
    run rust_parts "$WF" "$ev"
    assert_success
    assert_output 'all: CLIPPY_PER_CRATE=1 [Phone render harness] [Tilecast schema] [Save cargo]'
  done
  # Negative controls: one serial part on a pull request (it would save too), no clippy in any part, and a save from a part are each seen.
  sed "s/'\[\"tests\", \"lint\"\]'/'[\"all\"]'/" "$WF" >"$BATS_TEST_TMPDIR/serial.yml"
  run rust_parts "$BATS_TEST_TMPDIR/serial.yml" pull_request
  assert_output 'all: everything [Phone render harness] [Tilecast schema] [Save cargo]'
  sed "s/'\[\"tests\", \"lint\"\]'/'[\"tests\"]'/" "$WF" >"$BATS_TEST_TMPDIR/nolint.yml"
  run rust_parts "$BATS_TEST_TMPDIR/nolint.yml" pull_request
  assert_output 'tests: CLIPPY=0 [Phone render harness] [Tilecast schema]'
  sed "s/'\[\"all\"\]'/'[\"tests\", \"lint\"]'/; s/ && matrix.part == 'all'//" "$WF" >"$BATS_TEST_TMPDIR/partsave.yml"
  run rust_parts "$BATS_TEST_TMPDIR/partsave.yml" schedule
  assert_line 'lint: RUST_TESTS=0 CLIPPY_PER_CRATE=1 [Save cargo]'
  # And a workflow that lost the per-crate setting.
  sed '/^          PER_CRATE: /d' "$WF" >"$BATS_TEST_TMPDIR/shared.yml"
  run rust_parts "$BATS_TEST_TMPDIR/shared.yml" merge_group
  assert_line 'lint: RUST_TESTS=0'
}

@test "every tests.yml job but the hosted queue-bin, fast and lint runs where the one &pool or &job-pod anchor says" {
  run runs_on "$WF"
  assert_success
  [[ "$output" == *"&pool "* ]] || fail "no job defines the &pool anchor: $output"
  [[ "$output" == *"&job-pod "* ]] || fail "no job defines the &job-pod anchor: $output"
  run off_pool "$WF"
  assert_success
  assert_output ''
  # Negative control: a job with a literal label is named.
  sed '/^  gate:$/,/^  [a-z]/ s/^    runs-on: \*pool$/    runs-on: ubuntu-24.04/' "$WF" >"$BATS_TEST_TMPDIR/literal.yml"
  run off_pool "$BATS_TEST_TMPDIR/literal.yml"
  assert_output 'gate'
  # Negative control: a job pasting the job-pod expression is named.
  jp=$(sed -nE 's/^    runs-on: &job-pod (.*)$/\1/p' "$WF")
  awk -v jp="$jp" '/^  queue-bin-base:$/ { l = 1 } l && /^    runs-on: \*job-pod$/ { print "    runs-on: " jp; l = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/pasted.yml"
  run off_pool "$BATS_TEST_TMPDIR/pasted.yml"
  assert_output 'queue-bin-base'
}

@test "the &job-pod anchor is the pool the image job names with its image, else the &pool choice" {
  local pool want
  pool=$(sed -nE 's/^    runs-on: &pool \$\{\{ fromJSON\((.*)\) \}\}$/\1/p' "$WF")
  [ -n "$pool" ] || fail "no expression read from the &pool anchor"
  want="    runs-on: &job-pod \${{ fromJSON(needs.image.outputs.job-pod != '' && needs.image.outputs.job-pod || ($pool)) }}"
  run grep -cxF -- "$want" "$WF"
  assert_output 1
  # The image job names the pool only beside its image, so a --failed rerun reusing both agrees.
  run grep -cxF -- "      job-pod: \${{ vars.LINUX_RUNNER_JOB_POD != '' && steps.editors.outputs.ref != '' && vars.LINUX_RUNNER_JOB_POD || '' }}" "$WF"
  assert_output 1
  # Negative control: a fallback that drifted from the &pool choice is not the anchor's.
  sed "/^    runs-on: &job-pod /s/ubuntu-24.04/ubuntu-22.04/" "$WF" >"$BATS_TEST_TMPDIR/drift.yml"
  run grep -cxF -- "$want" "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 0
}

# pool_cap_reads <dir>: each line of the CI code under <dir> that reads a count limiting how many jobs go to
# the home pool. Why: the human ordered it out (2026-12-22): set to 46 and then 19, it held jobs back
# while the home machines sat half idle. Placement by size decides (ci.md, Runners).
pool_cap_reads() {
  (cd "$1" && grep -rnE 'CI_POOL_|POOL_(CAP|ROOM)|--with-pool' .github/workflows .github/actions) || [ $? = 1 ]
}

@test "no count caps how many jobs go to the home pool" {
  local root="$BATS_TEST_DIRNAME/../.." copy="$BATS_TEST_TMPDIR/copy" planted
  run pool_cap_reads "$root"
  assert_success
  assert_output ''
  # Negative controls: the cap that was removed, and the same cap read from a runner's room.
  for planted in '      POOL_CAP: ${{ vars.CI_POOL_CAP }}' '      ROOM: ${{ env.CI_POOL_ROOM }}'; do
    rm -rf "$copy" && mkdir -p "$copy/.github"
    cp -r "$root/.github/workflows" "$root/.github/actions" "$copy/.github/"
    printf '%s\n' "$planted" >>"$copy/.github/workflows/tests.yml"
    run pool_cap_reads "$copy"
    assert_success
    assert_output --partial "$planted"
  done
}

# route_faults <wf>: a same-repo PR job that a label can send to GitHub-hosted, or a label event that re-runs the
# PR. A fork goes wholly hosted; a same-repo PR's jobs go where the file says, never by a label (ci.md, Runners).
route_faults() {
  local n
  grep -E 'runs-on:.*labels\.\*\.name' "$1" | sed -E 's/^ +//; s/^(.{40}).*/\1/; s/^/routes on a label: /'
  ! grep -qE '^    types: \[[a-z, _]*labeled' "$1" || echo "on: a label re-runs the PR"
  n=$(grep -cE 'runs-on: .*LINUX_RUNNER_LIGHT' "$1") || true
  [ "$n" -ge 2 ] || echo "runs-on: only $n expressions read the pool variable"
}

@test "no label routes a same-repo PR's jobs to GitHub-hosted runners, and no label re-runs it (the ci-front label is gone)" {
  run route_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: the ci-front clause back on &pool, and the labeled trigger back.
  sed "0,/runs-on: &pool \${{ fromJSON(/s//runs-on: \&pool \${{ fromJSON(!contains(github.event.pull_request.labels.*.name, 'ci-front') \&\& /" "$WF" >"$BATS_TEST_TMPDIR/pool.yml"
  run route_faults "$BATS_TEST_TMPDIR/pool.yml"
  assert_output --partial "routes on a label"
  sed "s/^    types: \[opened, synchronize, reopened\]/    types: [opened, synchronize, reopened, labeled]/" "$WF" >"$BATS_TEST_TMPDIR/types.yml"
  run route_faults "$BATS_TEST_TMPDIR/types.yml"
  assert_output --partial "a label re-runs the PR"
}

@test "no workflow's runs-on reads a label, and gate guard's own same-repo run reads the pool variable" {
  local wfdir="$BATS_TEST_DIRNAME/../../.github/workflows" gg='runs-on: .*full_name == github\.repository && vars\.LINUX_RUNNER_LIGHT'
  run grep -lE '(runs-on|SHARD_FORK):.*labels\.\*\.name' "$wfdir"/*.yml
  assert_output ''
  run grep -cE "$gg" "$wfdir/gate-guard.yml"
  assert_output 1
  # Negative control: gate guard's own run sent hosted again.
  sed 's/&& vars\.LINUX_RUNNER_LIGHT || /\&\& '"'"'"ubuntu-24.04"'"'"' || /' "$wfdir/gate-guard.yml" >"$BATS_TEST_TMPDIR/gg.yml"
  run grep -cE "$gg" "$BATS_TEST_TMPDIR/gg.yml"
  assert_output 0
}

@test "fleet-agent.yml's plan job runs where the &pool anchor says, and the image job where the plan picks (ar-11876)" {
  local pool fa="$BATS_TEST_DIRNAME/../../.github/workflows/fleet-agent.yml"
  pool=$(sed -nE 's/^    runs-on: &pool (\$\{\{ fromJSON\(.*\) \}\})$/\1/p' "$WF")
  [ -n "$pool" ] || fail "no expression read from the &pool anchor"
  run grep -cxF -- "    runs-on: $pool" "$fa"
  assert_output 1
  run awk '/^  [a-z]+:$/ { job = $1 } /^    runs-on: / { print job, $0 }' "$fa"
  assert_line --index 0 "plan:     runs-on: $pool"
  assert_line --index 1 'image:     runs-on: ${{ fromJSON(needs.plan.outputs.runs-on) }}'
  # Negative control: a copy whose fork test drifted is not the anchor's.
  sed "/^    runs-on: /s/head.repo.full_name == github.repository/head.repo.fork == false/" "$fa" >"$BATS_TEST_TMPDIR/drift.yml"
  run grep -cxF -- "    runs-on: $pool" "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 0
}

# image_faults <wf>: "<job>: <fault>" for a job that takes or loads the test image wrongly. Every job
# on the job-pod anchor, and every job with a test-image step but the image job that seeds the
# registry, takes an image job output as its job container (an image line naming
# needs.image.outputs.*), needs the image job, and loads the image only when that output is ''.
# A job GitHub-hosted by name is no pod of ours and cannot reach the registry, so it loads the image itself.
image_faults() {
  awk -v q="'" '
    function done() { if (job != "image" && (jp || loads)) { if (outs == "" && !hosted) print job ": no job container from the image job"; if (!waits) print job ": does not need the image job" } }
    /^  [A-Za-z0-9_-]+:$/ { done(); job = $1; sub(/:$/, "", job); jp = 0; hosted = 0; loads = 0; outs = ""; waits = 0; next }
    /^    runs-on: [&*]job-pod( |$)/ { jp = 1 }
    /^    runs-on: ubuntu-[0-9.]+$/ { hosted = 1 }
    /^      image: \$\{\{ .*needs\.image\.outputs\./ { s = $0; while (match(s, /needs\.image\.outputs\.[a-z0-9-]+/)) { outs = outs substr(s, RSTART + 20, RLENGTH - 20) " "; s = substr(s, RSTART + RLENGTH) } }
    /^    needs:.*(\[|[ ,])image([],]|$)/ { waits = 1 }
    /^      - / { cond = "" }
    /^(      - |        )if: / { cond = $0 }
    /uses: \.\/\.github\/actions\/test-image$/ {
      loads = 1
      if (job != "image" && outs != "") { n = split(outs, o, " "); ok = 0; for (i = 1; i <= n; i++) if (index(cond, "needs.image.outputs." o[i] " == " q q)) ok = 1; if (!ok) print job ": loads the test image inside it" }
    }
    END { done() }
  ' "$1"
}

@test "no job loads the test image inside its own pod, and a job on the job pod runs in the image job's image (ar-11381)" {
  run runs_on "$WF"
  run awk '$2 ~ /^[&*]job-pod$/ { print $1 }' <<<"$output"
  assert_output "$(printf '%s\n' ui queue-bin-base fail-before)"
  run image_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: queue-bin-base without its container, and with a test-image step that always runs.
  sed '/^  queue-bin-base:$/,/^  [a-z]/{/^      image: /d}' "$WF" >"$BATS_TEST_TMPDIR/nocontainer.yml"
  run image_faults "$BATS_TEST_TMPDIR/nocontainer.yml"
  assert_output 'queue-bin-base: no job container from the image job'
  sed "/^  queue-bin-base:\$/,/^  [a-z]/ s/^      - if: needs.image.outputs.rust-image == ''\$/      - if: always()/" "$WF" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run image_faults "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_output 'queue-bin-base: loads the test image inside it'
  # One that does not wait for the image job would run before the registry holds the image.
  sed '/^  queue-bin-base:$/,/^  [a-z]/ s/^    needs: image$/    needs: queue-bin/' "$WF" >"$BATS_TEST_TMPDIR/nowait.yml"
  run image_faults "$BATS_TEST_TMPDIR/nowait.yml"
  assert_output 'queue-bin-base: does not need the image job'
  # queue-bin-base runs in the rust stage: its load guarded on the editors image is still a load inside it, and
  # a container image that is no output of the image job is no job container.
  sed "/^  queue-bin-base:\$/,/^  [a-z]/ s/needs.image.outputs.rust-image == ''/needs.image.outputs.editors-image == ''/" "$WF" >"$BATS_TEST_TMPDIR/wrongguard.yml"
  run image_faults "$BATS_TEST_TMPDIR/wrongguard.yml"
  assert_output 'queue-bin-base: loads the test image inside it'
  sed "/^  queue-bin-base:\$/,/^  [a-z]/ s/^      image: .*/      image: debian:trixie-slim/" "$WF" >"$BATS_TEST_TMPDIR/foreign.yml"
  run image_faults "$BATS_TEST_TMPDIR/foreign.yml"
  assert_output 'queue-bin-base: no job container from the image job'
  # A job on a set of its own is held to it too: rust loading the image on its dind pod again.
  sed '/^  rust:$/,/^  [a-z]/{/^      image: /d}' "$WF" >"$BATS_TEST_TMPDIR/dind.yml"
  run image_faults "$BATS_TEST_TMPDIR/dind.yml"
  assert_output 'rust: no job container from the image job'
  # queue-bin loads the image itself only because it is GitHub-hosted: moved to a pod, it is named.
  sed '/^  queue-bin:$/,/^  [a-z]/ s/^    runs-on: .*/    runs-on: *pool/' "$WF" >"$BATS_TEST_TMPDIR/podbin.yml"
  run image_faults "$BATS_TEST_TMPDIR/podbin.yml"
  assert_output 'queue-bin: no job container from the image job'
}

# shard_step <wf>: the Fast tier shard step's run script
shard_step() { awk '/^      - name: Fast tier shard$/ { s = 1 } s && /^        run: \|$/ { r = 1; next } r && !/^          / { exit } r { sub(/^          /, ""); print }' "$1"; }

@test "a run step gets the pool runner's bash in a container job too, and a shard that reads no files it was given fails" {
  # A container job falls back to sh for a run step with no shell; dash reads $(<file) as empty (ar-6186).
  run sed -n '/^defaults:$/,/^[a-z]/p' "$WF"
  assert_line --index 1 '  run:'
  assert_line --index 2 '    shell: bash -e {0}'
  run grep -nE '^ +shell: (/bin/|/usr/bin/)?(sh|dash)( |$)' "$WF"
  assert_failure
  run grep -n '^    defaults:' "$WF"
  assert_failure
  shard_step "$WF" >"$BATS_TEST_TMPDIR/fast-step.sh"
  grep -q 'files=\$(<"\$RUNNER_TEMP/files")' "$BATS_TEST_TMPDIR/fast-step.sh" || fail "no shard script: $(cat "$BATS_TEST_TMPDIR/fast-step.sh")"
  # The whole step parses: an apostrophe in a quoted ${x:-word} once unbalanced it, and every shard with files exited 2.
  run bash -n "$BATS_TEST_TMPDIR/fast-step.sh"
  assert_success
  : >"$BATS_TEST_TMPDIR/files"
  RUNNER_TEMP=$BATS_TEST_TMPDIR run bash -e "$BATS_TEST_TMPDIR/fast-step.sh"
  assert_failure 1
  assert_output --partial '::error::this step read no files'
  # Negative control: under dash the same script reads a non-empty list as empty, so the guard trips.
  command -v dash >/dev/null || skip 'no dash to show the sh fallback'
  echo unit/a.bats >"$BATS_TEST_TMPDIR/files"
  RUNNER_TEMP=$BATS_TEST_TMPDIR run dash -e "$BATS_TEST_TMPDIR/fast-step.sh"
  assert_failure 1
  assert_output --partial "(shell: not bash)"
}

@test "the skills call passes the anchor's runner choice, fork rule included" {
  local cond
  cond=$(sed -nE 's/^    runs-on: &pool \$\{\{ fromJSON\((.*) && vars\.LINUX_RUNNER_LIGHT \|\| .*$/\1/p' "$WF")
  [ -n "$cond" ] || fail "no fork condition read from the &pool anchor"
  run sed -n '/^  skills:$/,/^  [a-z]/{/^      runs-on: /p}' "$WF"
  assert_success
  [[ "$output" == *"$cond && vars.LINUX_RUNNER_LIGHT"* ]] || fail "skills runs-on is not the anchor's choice ($cond): $output"
}

# host_installs <dir>: workflow and action lines that put a tool on the runner itself, outside a
# comment. A job's tools come from tests/Dockerfile, so a runner needs only docker (~/.local/src/docs/ci.md).
host_installs() {
  # GITHUB_PATH: a download put on PATH, as the bun step did before the image carried bun.
  grep -rnE '(^|[^A-Za-z0-9_-])(apt-get|apt install|dpkg -i|rustup|npm (install|ci)|pip3? install|cargo install|go install|brew install|curl [^#]*\| *(ba)?sh|GITHUB_PATH|uses: [^ ]*setup-)([^A-Za-z0-9_-]|$)' "$1" |
    grep -vE '^[^:]+:[0-9]+: *#' || true
}

@test "no workflow or action installs a tool on the runner" {
  local gh="$BATS_TEST_DIRNAME/../../.github"
  run host_installs "$gh"
  assert_success
  assert_output ''
  # Negative control: an apt step, a rustup step and a download put on PATH in a copy are all
  # named; a comment is not.
  cp -r "$gh" "$BATS_TEST_TMPDIR/gh"
  printf '      # rustup is not here\n      - run: sudo apt-get install -y stow\n      - run: rustup toolchain install 1.99.1\n      - run: echo "$RUNNER_TEMP/bun/bin" >>"$GITHUB_PATH"\n' >>"$BATS_TEST_TMPDIR/gh/workflows/tests.yml"
  run host_installs "$BATS_TEST_TMPDIR/gh"
  [ "${#lines[@]}" -eq 3 ] || fail "want the apt, rustup and GITHUB_PATH lines named: $output"
  [[ "$output" == *apt-get* && "$output" == *"rustup toolchain"* && "$output" == *GITHUB_PATH* ]]
}

# unguarded_downloads <wf>: the line of every download-artifact step with no timeout-minutes of its own
unguarded_downloads() {
  awk '
    function flush() { if (dl && !to) print start }
    /^      - / { flush(); start = NR; dl = 0; to = 0 }
    /^  [A-Za-z0-9_-]+:$/ { flush(); dl = 0; to = 0 }
    /^ {8}uses: actions\/download-artifact|^      - uses: actions\/download-artifact/ { dl = 1 }
    /^ {8}timeout-minutes:/ { to = 1 }
    END { flush() }' "$1"
}

@test "every artifact download step carries its own hang guard (run 50746921403: a hung one ate the job's clock and red the gate)" {
  run unguarded_downloads "$WF"
  assert_success
  assert_output ''
  # Negative control: a download step with no timeout-minutes is named by its line.
  printf '  probe:\n    steps:\n      - name: dl\n        uses: actions/download-artifact@v4\n' >"$BATS_TEST_TMPDIR/wf.yml"
  run unguarded_downloads "$BATS_TEST_TMPDIR/wf.yml"
  assert_output '3'
}

# kinds <wf>: "<job> <kind>" for every job that loads the test image, kind "-" when it names none
# A job names its stage in its env (6 spaces); the image job, which seeds every stage and the sweep's tmux versions, names one in each
# step's env (10 spaces), in the order they run.
kinds() {
  awk '
    /^  [A-Za-z0-9_-]+:$/ { if (job != "" && uses) print job, (kind == "" ? "-" : kind); job = $1; sub(/:$/, "", job); kind = ""; uses = 0 }
    /^( {6}| {10})TEST_IMAGE_KIND:/ { v = ($2 == "${{" ? "chosen" : $2); kind = (kind == "" ? v : kind "," v) }
    /uses: \.\/\.github\/actions\/test-image/ { uses = 1 }
    END { if (job != "" && uses) print job, (kind == "" ? "-" : kind) }
  ' "$1" | LC_ALL=C sort
}

@test "every job that loads the test image names its stage, and the stage has what the job runs" {
  run kinds "$WF"
  assert_success
  # The cheapest stage with the tools each job runs (tests/Dockerfile): the pool's link is shared,
  # so a job that loads more than it uses can run out its timeout in the restore (ar-5632).
  # The fast job runs in editors: some of its files run bun or nvim. lint loads it too, the stage the hosted cache holds.
  assert_output "$(printf '%s\n' 'fail-before chosen' 'fast editors' 'image editors,rust,full,full,full,full,full,chosen' 'lint editors' 'queue-bin rust' 'queue-bin-base rust' 'rust chosen' 'ui full')"
  # The fail-before kind is picked once, in the image job's fix step: editors, or rust when a changed file needs the toolchain (one that reads NOTES_BIN downloads queue-bin's notes instead). The fail-before job and the base's seed take it from there.
  run grep -cF 'fixkind=editors' "$WF"
  assert_output 1
  run grep -cF '[ -z "$fixtool" ] || fixkind=rust' "$WF"
  assert_output 1
  run grep -cE "TEST_IMAGE_KIND: \\$\\{\\{ (needs\\.image\\.outputs\\.fail-before-kind|steps\\.fix\\.outputs\\.kind) \\}\\}" "$WF"
  assert_output 2
  # The rust job's lint part needs the toolchain alone, its other parts the phone harness's chromium too.
  run grep -cF "TEST_IMAGE_KIND: \${{ matrix.part == 'lint' && 'rust' || 'full' }}" "$WF"
  assert_output 1
  # Each branch is a Dockerfile stage, so a typo cannot hide behind the "chosen" label.
  run grep -cE '^FROM .* AS (rust|editors)$' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_output 2
  # Negative control: a job with no kind is named "-".
  sed '/TEST_IMAGE_KIND: editors   # the stage hosted/d' "$WF" >"$BATS_TEST_TMPDIR/nokind.yml"
  run kinds "$BATS_TEST_TMPDIR/nokind.yml"
  assert_line 'lint -'
}

@test "a fix that changes the test image runs fail-before on the base in the base's own image (ar-11846)" {
  # The wiring: the fix step compares the two trees' tags, a seed step builds the base's stage from
  # the base's copy, the fail-before job's container prefers that ref, and with none it stops as a CI fault.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
img = jobs["image"]
fix = [s for s in img["steps"] if s.get("id") == "fix"][0]["run"]
print("archive" if "git archive -o \"$basetree.tar\" HEAD^1 -- \x27:(glob)tests/*\x27 .local/src/tmux/patched" in fix else "no archive")
print("compare" if "\"$basetree/tests/docker.sh\" --image" in fix and "fiximage=true" in fix else "no compare")
seed = [s for s in img["steps"] if s.get("id") == "fix-image"]
print(seed[0]["if"], seed[0]["uses"], seed[0]["with"]["path"], seed[0]["with"]["seed"]) if seed else print("no seed")
print(img["outputs"]["fail-before-image"])
fb = jobs["fail-before"]
print(fb["container"]["image"])
print(fb["steps"][0]["if"])' "$WF"
  assert_output "$(printf '%s\n' archive compare \
    "steps.fix.outputs.image == 'true' ./.github/actions/test-image \${{ steps.fix.outputs.base-tree }} True" \
    "\${{ vars.LINUX_RUNNER_JOB_POD != '' && steps.fix-image.outputs.ref || '' }}" \
    "\${{ needs.image.outputs.fail-before-image || (needs.image.outputs.fail-before-kind == 'rust' && needs.image.outputs.rust-image || needs.image.outputs.editors-image) }}" \
    "needs.image.outputs.fail-before-image-changed == 'true' && needs.image.outputs.fail-before-image == ''")"
  # The action names and builds the image from the tree its path input gives.
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  run python3 -I -c 'import sys, yaml
steps = {s.get("id"): s for s in yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]}
print(steps["tag"].get("working-directory"), steps["build"].get("working-directory"))' "$ACT"
  assert_output '${{ inputs.path }} ${{ inputs.path }}'
  # The premise the compare rests on: a copy of the build inputs whose Dockerfile alone differs (the
  # PR #7132 case) names another tag, and an untouched copy the same one.
  local t="$BATS_TEST_TMPDIR" src="$BATS_TEST_DIRNAME/../.."
  for d in a b; do
    mkdir -p "$t/$d/tests" "$t/$d/.local/src/tmux"
    cp "$src/tests/docker.sh" "$src/tests/Dockerfile" "$src/tests/rust-toolchain" "$src/tests/cargo-ci.env" "$src/tests/cpus.sh" "$t/$d/tests/"
    cp -r "$src/.local/src/tmux/patched" "$t/$d/.local/src/tmux/"
  done
  a=$(TEST_IMAGE_KIND=editors "$t/a/tests/docker.sh" --image)
  [ "$a" = "$(TEST_IMAGE_KIND=editors "$t/b/tests/docker.sh" --image)" ] || fail "two copies of one tree named two tags"
  echo 'RUN true' >>"$t/b/tests/Dockerfile"
  [ "$a" != "$(TEST_IMAGE_KIND=editors "$t/b/tests/docker.sh" --image)" ] || fail "a Dockerfile change kept the tag $a"
}

@test "every test-image and cargo-cache step passes the registry address and secret, and the action hardcodes no address" {
  uses=$(grep -cE "uses: \./(base/)?\.github/actions/(test-image|cargo-cache|fleet-bin)\$" "$WF")
  [ "$(grep -c "uses: \./\.github/actions/cargo-cache\$" "$WF")" -eq 7 ] || fail "want the rust restore and save, queue-bin-save's fleet-bin restore and save, the image job's base fronts lookup, and the pool handoff's save and restore (fleet-bin-base)"
  [ "$uses" -ge 12 ] || fail "want every job loading the image or the cargo cache counted, got $uses"
  run grep -c '^          registry: \${{ vars\.CI_REGISTRY }}$' "$WF"
  assert_output "$uses"
  run grep -c '^          registry-password: \${{ secrets\.CI_REGISTRY_PASSWORD }}$' "$WF"
  assert_output "$uses"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  # The address is the home LAN's and this repo is public (the sensitive-token scan): it is a repo variable.
  run grep -cE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+' "$ACT"
  assert_output "0"
  # Hosted runners cannot reach the LAN: the registry step is for self-hosted ones only.
  run grep -c "runner.environment == 'self-hosted'" "$ACT"
  assert_output "1"
  CC="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache"
  FB="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin"
  run grep -lE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+' "$CC/action.yml" "$CC/cargo-cache.sh" "$FB/action.yml" "$FB/fleet-bin.sh"
  assert_failure
  assert_output ''
  run grep -c "runner.environment == 'self-hosted'" "$CC/action.yml"
  assert_output "1"
}

# notes_bin_faults <wf>: why a bats case that skips without NOTES_BIN (the real notes binary) would run
# nowhere, one a line: agent_queue_story_row.bats's end to end case once never ran in CI (ar-3030).
# queue-bin builds notes and uploads it as test-bin; every fast shard downloads that before its step and
# passes it as NOTES_BIN, so each such file runs once, in its shard. notes_bin_strays names the files that
# need it outside those tiers. The two are apart so the workflow's negative controls do not rescan every
# bats file: six scans took 242s and pushed fast unit 2/24 past its shard deadline (ar-12815).
notes_bin_faults() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
qb = jobs["queue-bin"]["steps"]
if not any("cargo build --locked --manifest-path .local/src/notes-cli/Cargo.toml --features fixtures" in s.get("run", "") for s in qb):
    print("queue-bin: builds no notes with its fixtures")
if not any(s.get("uses", "").startswith("actions/upload-artifact@") and s["with"].get("name") == "test-bin"
           and ".local/src/target/debug/notes" in s["with"].get("path", "") for s in qb):
    print("queue-bin: uploads no notes as test-bin")
got = False
for s in jobs["fast"]["steps"]:
    w = s.get("with") or {}
    if s.get("uses") == "./.github/actions/queue-bin" and w.get("name") == "test-bin" and w.get("path") == ".local/src/target/debug":
        got = True
    if s.get("name") == "Fast tier shard":
        if "tests/docker.sh test-files NOTES_BIN=.local/src/target/debug/notes FILES=" not in s.get("run", ""):
            print("fast: the shard step passes no NOTES_BIN")
        if not got:
            print("fast: no test-bin download before the shard step")
got = False
for s in jobs["fail-before"]["steps"]:
    w = s.get("with") or {}
    if s.get("uses") == "./.github/actions/queue-bin" and w.get("name") == "test-bin" and w.get("path") == ".local/src/target/debug" \
            and s.get("if") == "needs.image.outputs.fail-before-notes == 'true'":
        got = True
    if "NOTES_BIN=.local/src/target/debug/notes" in s.get("run", "") and not got:
        print("fail-before: no flagged test-bin download before the step that passes NOTES_BIN")
if "needs.image.outputs.fail-before-notes != 'true'" not in jobs["fail-before"]["if"]:
    print("fail-before: a notes-flagged fix may run without queue-bin's success")
PY
}

# notes_bin_strays <tests dir>: each bats file that needs the real notes outside the tiers the shards run.
# tests/needs.sh reads the guard, in the file and the helpers it loads: a guard in a helper function
# counts only for its callers.
notes_bin_strays() {
  (cd "$1" && shopt -s nullglob && ./needs.sh notes */*.bats */*/*.bats) | grep -vE '^(unit|integ)/' | sed 's/$/: outside the tiers the shards run/' || true
}

@test "every bats file with a case that needs the real notes runs in a fast shard, which has it" {
  run notes_bin_faults "$WF"
  assert_success
  assert_output ''
  run notes_bin_strays "$BATS_TEST_DIRNAME/.."
  assert_success
  assert_output ''
  # Negative controls: a shard step with no NOTES_BIN, a fast job that downloads no test-bin, and a
  # queue-bin whose upload leaves notes out.
  sed 's#tests/docker.sh test-files NOTES_BIN=.local/src/target/debug/notes FILES=#tests/docker.sh test-files FILES=#' "$WF" >"$BATS_TEST_TMPDIR/nobin.yml"
  run notes_bin_faults "$BATS_TEST_TMPDIR/nobin.yml"
  assert_output 'fast: the shard step passes no NOTES_BIN'
  sed '/^  fast:$/,/^  ui:$/ {/^      - &test-bin$/,/^          path: /d}' "$WF" | sed 's/^      - \*test-bin$/      - uses: .\/.github\/actions\/queue-bin\n        with:\n          name: test-bin\n          path: .local\/src\/target\/debug/' >"$BATS_TEST_TMPDIR/nodl.yml"
  run notes_bin_faults "$BATS_TEST_TMPDIR/nodl.yml"
  assert_output 'fast: no test-bin download before the shard step'
  sed '\#^            .local/src/target/debug/notes$#d' "$WF" >"$BATS_TEST_TMPDIR/noup.yml"
  run notes_bin_faults "$BATS_TEST_TMPDIR/noup.yml"
  assert_output 'queue-bin: uploads no notes as test-bin'
  # fail-before: a notes-flagged fix downloads test-bin before it passes NOTES_BIN, and waits on queue-bin.
  sed "s#if: needs.image.outputs.fail-before-notes == 'true'#if: false#" "$WF" >"$BATS_TEST_TMPDIR/nofb.yml"
  run notes_bin_faults "$BATS_TEST_TMPDIR/nofb.yml"
  assert_output 'fail-before: no flagged test-bin download before the step that passes NOTES_BIN'
  sed "s#needs.image.outputs.fail-before-notes != 'true'#true#" "$WF" >"$BATS_TEST_TMPDIR/nofbq.yml"
  run notes_bin_faults "$BATS_TEST_TMPDIR/nofbq.yml"
  assert_output "fail-before: a notes-flagged fix may run without queue-bin's success"
  # A file in a tier no shard runs is named (the ui tier runs on its own, with no NOTES_BIN).
  mkdir -p "$BATS_TEST_TMPDIR/t/ui"
  cp "$BATS_TEST_DIRNAME/../needs.sh" "$BATS_TEST_TMPDIR/t/"
  printf '@test "a" {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >"$BATS_TEST_TMPDIR/t/ui/x.bats"
  run notes_bin_strays "$BATS_TEST_TMPDIR/t"
  assert_output 'ui/x.bats: outside the tiers the shards run'
}

# notes_pin_misses <pins>: each crate the notes binary links and each file it embeds (crate_embeds) that no
# <pins> key with the @notes target covers, one a line. The shards run only the files a PR picks, so a change to
# one must pick the real-notes cases, as the notes job did by running them on every PR (ar-11786).
notes_pin_misses() {
  local root=$BATS_TEST_DIRNAME/../.. c
  python3 -I - "$1" 3< <(cd "$root" && {
    for c in notes-cli $(sed -n 's/^\([a-z-]*\) *= *{ *path *= *"\.\.\/\([a-z-]*\)".*/\2/p' .local/src/notes-cli/Cargo.toml); do
      echo ".local/src/$c/"
    done
    crate_embeds .local/src/notes-cli
  } | sort -u) <<'PY'
import os, sys
keys = [l.split()[0] for l in open(sys.argv[1]) if l.strip() and not l.startswith("#") and "@notes" in l.split("#")[0].split()[1:]]
for p in os.fdopen(3).read().split():
    if not any(p == k or (k.endswith("/") and p.startswith(k)) for k in keys):
        print(p)
PY
}

@test "every crate notes links and every file it embeds pins the real-notes cases" {
  local pins=$BATS_TEST_DIRNAME/../pins.txt
  run notes_pin_misses "$pins"
  assert_success
  assert_output ''
  # Negative controls: an embedded file's key dropped, and a linked crate's.
  grep -vx '\.local/lib/judge\.sh  @notes' "$pins" >"$BATS_TEST_TMPDIR/file.txt"
  run notes_pin_misses "$BATS_TEST_TMPDIR/file.txt"
  assert_output '.local/lib/judge.sh'
  grep -vx '\.local/src/agent-core/  @notes' "$pins" >"$BATS_TEST_TMPDIR/crate.txt"
  run notes_pin_misses "$BATS_TEST_TMPDIR/crate.txt"
  assert_output --partial '.local/src/agent-core/'$'\n'
}

# A pull request that changes a file notes embeds runs every real-notes file in that tier and nothing else from the pin.
@test "an @notes pin picks every file with a real-notes case" {
  local real=$BATS_TEST_DIRNAME/../..
  git init -q "$BATS_TEST_TMPDIR/r" && cd "$BATS_TEST_TMPDIR/r"
  git config user.email t@t && git config user.name t
  mkdir -p tests/unit/sub .local/lib
  cp "$real/tests/pr-files.sh" "$real/tests/needs.sh" tests/ && : >tests/broad.txt
  printf '.local/lib/judge.sh  @notes\n' >tests/pins.txt
  printf '@test "a" {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >tests/unit/sub/real.bats
  printf '@test "a" {\n  if [ -n "${NOTES_BIN:-}" ]; then :; fi\n}\n' >tests/unit/cond.bats
  printf '@test "a" { true; }\n' >tests/unit/plain.bats
  echo 1 >.local/lib/judge.sh && echo 1 >.local/lib/other.sh
  git add -A && git commit -qm base
  echo 2 >.local/lib/judge.sh && git commit -qam judge
  run tests/pr-files.sh unit HEAD~1
  assert_success
  assert_output "unit/cond.bats"$'\n'"unit/sub/real.bats"
  # Negative control: a path with no pin picks nothing.
  echo 2 >.local/lib/other.sh && git commit -qam other
  run tests/pr-files.sh unit HEAD~1
  assert_success
  assert_output ''
}

# NOTES_BIN names the real notes the harness built, and every fast shard exports it (tests/Makefile), so a
# script that read it as its own override ran the real notes where its test stubbed notes on PATH:
# integ/notes_find.bats failed in the merge queue (ar-11786). No script outside tests/ and CI reads it.
notes_bin_readers() {
  git -C "$1" grep -lw NOTES_BIN -- ':!tests/' ':!.github/' ':!*.md' ':!.local/src/notes-cli/tests/' ':!.config/shape-grow/'
}

@test "no shipped script reads NOTES_BIN" {
  run notes_bin_readers "$BATS_TEST_DIRNAME/../.."
  assert_output ''
  # Negative control: a script that reads it is named; a test that does is not.
  local r=$BATS_TEST_TMPDIR/r
  mkdir -p "$r/.local/src/tmux" "$r/tests" && git init -q "$r"
  echo 'n="${NOTES_BIN:-notes}"' >"$r/.local/src/tmux/x.sh"
  echo 'n="${NOTES_BIN:-notes}"' >"$r/tests/x.bats"
  git -C "$r" add -A
  run notes_bin_readers "$r"
  assert_output '.local/src/tmux/x.sh'
}

@test "needs.sh reads a helper's guard at any depth, with one .bash suffix (ar-11390)" {
  d="$BATS_TEST_TMPDIR/needs"
  mkdir -p "$d"
  printf '@test "a" { true; }\n' >"$d/plain.bats"
  printf "load 'h.bash'\n@test \"a\" { true; }\n" >"$d/direct.bats"
  printf "load 'outer'\n@test \"a\" { true; }\n" >"$d/nested.bats"
  printf "load 'unguarded.bash'\n@test \"a\" { true; }\n" >"$d/ctrl.bats"
  printf 'setup() {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >"$d/h.bash"
  printf "load 'h'\n" >"$d/outer.bash"
  printf "load 'ctrl_inner'\n" >"$d/unguarded.bash"
  printf 'true\n' >"$d/ctrl_inner.bash"
  run "$BATS_TEST_DIRNAME/../needs.sh" notes "$d"/*.bats
  assert_success
  assert_output "$d/direct.bats
$d/nested.bats"
  # Negative control: a guard function two loads deep reaches only a file that calls it.
  printf 'guard_notes() {\n  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"\n}\n' >"$d/ctrl_inner.bash"
  run "$BATS_TEST_DIRNAME/../needs.sh" notes "$d/ctrl.bats"
  assert_failure
  printf "load 'unguarded.bash'\nsetup() { guard_notes; }\n" >"$d/ctrl.bats"
  run "$BATS_TEST_DIRNAME/../needs.sh" notes "$d/ctrl.bats"
  assert_output "$d/ctrl.bats"
  # A load cycle ends, and still finds the guard in it.
  printf "load 'h'\n" >"$d/h.bash.tmp" && cat "$d/h.bash" >>"$d/h.bash.tmp" && mv "$d/h.bash.tmp" "$d/h.bash"
  run timeout 10 "$BATS_TEST_DIRNAME/../needs.sh" notes "$d/direct.bats"
  assert_output "$d/direct.bats"
}

@test "only a seed run of the test-image action pushes" {
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  push=$(sed -n '/^    - id: push$/,/^    # /p' "$ACT")
  [[ "$push" == *"inputs.seed == 'true'"* ]] || fail "the push step is not seed-only: $push"
  # Negative control: a push that loses the seed condition is not seed-only.
  sed "/^    - id: push\$/,/^      shell/ s/inputs.seed == 'true' && //" "$ACT" >"$BATS_TEST_TMPDIR/push.yml"
  run sed -n '/^    - id: push$/,/^    # /p' "$BATS_TEST_TMPDIR/push.yml"
  [[ "$output" != *"inputs.seed == 'true'"* ]]
}

# dflt_tmux: the tmux version docker.sh runs with none named
dflt_tmux() {
  local dflt
  dflt=$(sed -nE 's/^TMUX_REF="\$\{TMUX_REF:-([^}]*)\}"$/\1/p' "$BATS_TEST_DIRNAME/../docker.sh")
  [ -n "$dflt" ] || fail "no default TMUX_REF read from docker.sh"
  echo "$dflt"
}

# unseeded <wf>: tmux versions of the ui sweep matrix, bar docker.sh's default (the image job's own
# steps), with no seed step in the image job
unseeded() {
  local v dflt
  dflt=$(dflt_tmux)
  for v in $(grep -E "^ +tmux: .*sweep" "$1" | grep -oE '"3\.[0-9a-z]+"' | tr -d '"' | sort -u); do
    [ "$v" = "$dflt" ] || grep -qF "          tmux: '$v'" "$1" || echo "$v"
  done
}

@test "the image job seeds every tmux version the ui drift sweep loads, and maps each to its ref" {
  run unseeded "$WF"
  assert_success
  assert_output ''
  run unmapped "$WF"
  assert_success
  assert_output ''
  # Negative control: a ui-images entry that names another version's ref is named.
  sed '/^      ui-images: /s/steps\.full35\.outputs\.ref, steps\.full36/steps.full36.outputs.ref, steps.full36/' "$WF" >"$BATS_TEST_TMPDIR/unmapped.yml"
  run unmapped "$BATS_TEST_TMPDIR/unmapped.yml"
  assert_output '3.5a'
  # Negative control: a sweep version with no seed step is named.
  sed "/tmux: '3.6a'/d" "$WF" >"$BATS_TEST_TMPDIR/unseeded.yml"
  run unseeded "$BATS_TEST_TMPDIR/unseeded.yml"
  assert_output '3.6a'
}

# unmapped <wf>: tmux versions of the ui sweep matrix whose entry in the image job's ui-images is not
# the ref of the step that seeds that version; the ui job takes its job container from that entry
unmapped() {
  local dflt
  dflt=$(dflt_tmux)
  python3 -I -c 'import re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
seeds = {s["with"].get("tmux", sys.argv[2]): s.get("id") for s in jobs["image"]["steps"] if s.get("env", {}).get("TEST_IMAGE_KIND") == "full"}
fmt, args = re.search(r"format\(\x27(.*?)\x27, (.*?)\) \|\|", jobs["image"]["outputs"]["ui-images"]).groups()
entries, args = dict(re.findall(r"\x22(3\.[0-9a-z]+)\x22:\x22\{(\d+)\}\x22", fmt)), args.split(", ")
for v in sorted(set(re.findall(r"\x22(3\.[0-9a-z]+)\x22", jobs["ui"]["strategy"]["matrix"]["tmux"]))):
    if v not in entries or args[int(entries[v])] != "steps.%s.outputs.ref" % seeds.get(v):
        print(v)' "$1" "$dflt"
}

# reg_step <action.yml>: the registry step's script, the one that pulls (or, for a seed, probes)
reg_step() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
print([s for s in steps if s.get("id") == "reg"][0]["run"])' "$1"
}

# run_reg <seed> <docker exit>: the registry step against a stub docker whose pull and manifest read exit with the code (login: STUB_LOGIN_RC)
run_reg() {
  local ACT="${ACTION:-$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml}"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '%s\n' '#!/bin/bash' 'case "$1" in pull | manifest) exit "$STUB_RC" ;; login) exit "${STUB_LOGIN_RC:-0}" ;; *) exit 0 ;; esac' >"$BATS_TEST_TMPDIR/bin/docker"
  chmod +x "$BATS_TEST_TMPDIR/bin/docker"
  reg_step "$ACT" >"$BATS_TEST_TMPDIR/reg.sh"
  [ -s "$BATS_TEST_TMPDIR/reg.sh" ] || fail "no reg step script read from $ACT"
  : >"$BATS_TEST_TMPDIR/out"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" STUB_LOGIN_RC="${STUB_LOGIN_RC:-0}" GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" STUB_RC="$2" SEED="$1" \
    TAG=cockpit-tests:t1 WEEK=2026-W48 REGISTRY=registry.invalid:5000 PASSWORD=x \
    bash -e -o pipefail "$BATS_TEST_TMPDIR/reg.sh"
}

@test "a pool pod's load stops at a failed pull: no cache restore, no build behind it" {
  export PULL_RETRY_DELAY=0
  run run_reg false 1
  assert_failure
  assert_output --partial "::error::registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:t1-2026-W48"
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 0
  # A pull that works is marked, with its seconds in the log.
  run run_reg false 0
  assert_success
  assert_output --regexp 'pulled registry.invalid:5000/.* in [0-9]+ s'
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 1
  # Negative control: a step whose error never exits lets the job on to the cache and the build.
  sed '/loads from the registry only/{n;d}' "$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml" >"$BATS_TEST_TMPDIR/noexit.yml"
  ACTION="$BATS_TEST_TMPDIR/noexit.yml" run run_reg false 1
  assert_success
}

@test "a seed run that finds no image in the registry warns and goes on to build it" {
  export PULL_RETRY_DELAY=0
  run run_reg true 1
  assert_success
  assert_output --partial "::warning::registry has no"
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 0
  run grep -c '^login=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 1
}

@test "a failed registry login stops a seed run and a load alike" {
  # The stub's login exits with STUB_LOGIN_RC.
  for seed in true false; do
    STUB_LOGIN_RC=1 run run_reg "$seed" 0
    assert_failure
    assert_output --partial "::error::registry login failed"
  done
}

@test "nothing after the registry step can load or build the image on a pool pod, and a failed push fails the seed" {
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  step() { python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
s = [s for s in steps if s.get("id") == sys.argv[2]][0]
print(s.get("if", ""), s.get("continue-on-error", ""), s.get("run", ""), sep="\n")' "$ACT" "$1"; }
  run step reg
  [[ "$output" != *$'\n'true$'\n'* ]] || fail "the reg step continues on error: $output"
  # The cache restore and the build need the registry not to have served the image.
  for id in cache build; do
    run step "$id"
    assert_output --partial "steps.reg.outputs.pulled != 'true'"
  done
  # A load run's cache restore is for a runner with no registry: the reg step ended the others.
  run step push
  assert_output --partial "exit 1"
}

# triggers <wf>: its events, sorted
triggers() { python3 -I -c 'import sys, yaml
print(sorted(yaml.safe_load(open(sys.argv[1]))[True]))' "$1"; }

@test "tests.yml runs on a pull request, the merge queue, the schedule and by hand, never on a push" {
  run triggers "$WF"
  assert_output "['merge_group', 'pull_request', 'schedule', 'workflow_dispatch']"
  # Negative control: a workflow that still has a push trigger is caught.
  sed 's/^  schedule:$/  push:\n    branches: [main]\n  schedule:/' "$WF" >"$BATS_TEST_TMPDIR/pushy.yml"
  run triggers "$BATS_TEST_TMPDIR/pushy.yml"
  assert_output "['merge_group', 'pull_request', 'push', 'schedule', 'workflow_dispatch']"
}

# cron_hours <wf>: the UTC hours the schedule fires, one per line, sorted
cron_hours() {
  python3 -I -c 'import sys, yaml
d = yaml.safe_load(open(sys.argv[1]))
hs = set()
for e in (d.get(True) or d.get("on"))["schedule"]:
    m, h, *rest = e["cron"].split()
    assert rest == ["*", "*", "*"], e
    hs.update(int(x) for x in h.split(","))
print("\n".join(str(x) for x in sorted(hs)))' "$1"
}

# fronts_only_shape <workflow>: a fronts-only manual run has a group of its own commit, runs no sweep, skips every
# suite job, and the gate counts exactly those as idle, so it builds and saves the fronts alone.
fronts_only_shape() {
  python3 -I -c 'import re, sys, yaml
v = yaml.safe_load(open(sys.argv[1]))
on = v.get("on", v.get(True))
assert on["workflow_dispatch"]["inputs"]["fronts-only"]["type"] == "boolean", "no fronts-only input"
assert "format('"'"'-fronts-{0}'"'"', github.sha)" in v["concurrency"]["group"], "a fronts-only run shares the manual group"
jobs = v["jobs"]
assert "!inputs.fronts-only" in jobs["image"]["env"]["SWEEP"], "a fronts-only run runs the sweep"
skip = sorted(n for n, j in jobs.items() if "!inputs.fronts-only" in str(j.get("if")))
keep = {"queue-guard", "image", "queue-bin", "queue-bin-save", "queue-bin-base", "fail-before", "gate"}
assert skip == sorted(set(jobs) - keep), "suite jobs a fronts-only run still runs: %s" % sorted(set(jobs) - keep - set(skip))
run = [s["run"] for s in jobs["gate"]["steps"] if s.get("name") == "Every gating job passed"][0]
idle = re.search(r"\"\$FRONTS_ONLY\" != true \] \|\| idle=(\S.*)", run).group(1).strip("'"'"'")
assert sorted(yaml.safe_load(idle)) == skip, "the gate idles %s, the run skips %s" % (idle, skip)' "$1"
}

@test "a fronts-only manual run is grouped by its commit and builds the fronts alone, so a newer main cannot replace it while pending (ar-13118)" {
  run fronts_only_shape "$WF"
  assert_success
  # Negative controls: the old shared group, and a suite job that runs on a fronts-only run, are each caught.
  sed "s/\${{ inputs.fronts-only && format('-fronts-{0}', github.sha) || '' }}//" "$WF" >"$BATS_TEST_TMPDIR/shared.yml"
  run fronts_only_shape "$BATS_TEST_TMPDIR/shared.yml"
  assert_failure
  assert_output --partial 'a fronts-only run shares the manual group'
  sed "/^  lint:\$/,/^    if:/s/ \&\& !inputs.fronts-only//" "$WF" >"$BATS_TEST_TMPDIR/lint.yml"
  run fronts_only_shape "$BATS_TEST_TMPDIR/lint.yml"
  assert_failure
  assert_output --partial "suite jobs a fronts-only run still runs: ['lint']"
}

@test "main's full suite runs at least every three hours, the drift sweep's run among them, and a manual run cannot cancel the pending schedule run" {
  # ci.md Tiers: the full suite runs on main at least every three hours.
  run cron_hours "$WF"
  assert_success
  gaps=$(printf '%s\n' "$output" | awk 'NR == 1 { first = $1 } NR > 1 && $1 - prev > 3 { bad = 1 } { prev = $1 } END { if (24 - prev + first > 3) bad = 1; print bad + 0 }')
  [ "$gaps" = 0 ] || fail "a gap of more than three hours between schedule runs: $output"
  # The cron SWEEP names is one the schedule lists.
  sweep=$(sed -nE "s/^      SWEEP: .*github\.event\.schedule == '([^']+)'.*/\1/p" "$WF")
  [ -n "$sweep" ] || fail "no SWEEP cron read from the image job"
  grep -qF -- "- cron: '$sweep'" "$WF" || fail "SWEEP names cron '$sweep', which no schedule entry lists"
  # One wire from SWEEP to every reader: the image job's output, its seed steps, the ui matrix,
  # and the matrix lists the five versions unseeded() reads.
  grep -qxF '      sweep: ${{ env.SWEEP }}' "$WF" || fail "the image job does not output SWEEP"
  [ "$(grep -cF "if: \${{ env.SWEEP == 'true' }}" "$WF")" = 4 ] || fail "not every sweep seed step reads SWEEP"
  [ "$(grep -E "^ +tmux: .*needs\.image\.outputs\.sweep == 'true'" "$WF" | grep -oE '"3\.[0-9a-z]+"' | wc -l)" = 6 ] || fail "the ui matrix does not read the image job's sweep"
  # The concurrency group keys on the firing cron, so a pending 04:17 sweep is not replaced by the next run.
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$WF"
  assert_output --partial '${{ github.event.schedule }}'
  # Negative control: a schedule left with only the sweep's cron (daily) leaves a gap.
  python3 -I -c 'import sys, re; s = open(sys.argv[1]).read(); open(sys.argv[2], "w").write(re.sub(r"\n    - cron: (?!." + re.escape(sys.argv[3]) + ").*", "", s))' "$WF" "$BATS_TEST_TMPDIR/daily.yml" "$sweep"
  run cron_hours "$BATS_TEST_TMPDIR/daily.yml"
  assert_output 4
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$WF"
  assert_output --partial '${{ github.event_name }}'
  # Negative control: a group without the event, as before, is caught.
  sed 's/^  group: shell-tests-\${{ github.ref }}-\${{ github.event_name }}/  group: shell-tests-${{ github.ref }}/' "$WF" >"$BATS_TEST_TMPDIR/group.yml"
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$BATS_TEST_TMPDIR/group.yml"
  refute_output --partial 'event_name'
}

# cancels_by <file> <ref|pr>: the file's concurrency block (workflow level for ref, the guard job's for pr) groups by that key and cancels in progress.
cancels_by() {
  local blk
  if [ "$2" = ref ]; then
    blk=$(sed -n '/^concurrency:$/,/^[a-z]/p' "$1")
    grep -qF 'github.ref }}' <<<"$blk" && grep -qE "cancel-in-progress: \\\$\\{\\{ github.ref != 'refs/heads/main'( && github.event_name != 'merge_group')? \\}\\}" <<<"$blk"
  else
    blk=$(sed -n '/^  guard:$/,$p' "$1" | sed -n '/^    concurrency:$/,/cancel-in-progress/p')
    grep -qF 'github.event.pull_request.number || github.run_id' <<<"$blk" && ! grep -qF 'github.ref' <<<"$blk" && grep -qF 'cancel-in-progress: true' <<<"$blk"
  fi
}

@test "a new push cancels the branch's older runs: tests and fleet-agent by ref, gate guard by PR number (ar-6899)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows" f
  for f in tests fleet-agent; do cancels_by "$wf/$f.yml" ref; done
  # gate-guard's callers run it on pull_request_target, where github.ref is the base: its group is the PR number.
  cancels_by "$wf/gate-guard.yml" pr
  # Negative controls: no cancel line, a group on the ref, and a ref workflow with its cancel dropped are each caught.
  grep -v 'cancel-in-progress: true' "$wf/gate-guard.yml" >"$BATS_TEST_TMPDIR/nocancel.yml"
  run cancels_by "$BATS_TEST_TMPDIR/nocancel.yml" pr
  assert_failure
  sed 's/group: gate-guard-.*/group: gate-guard-${{ github.ref }}/' "$wf/gate-guard.yml" >"$BATS_TEST_TMPDIR/refgroup.yml"
  run cancels_by "$BATS_TEST_TMPDIR/refgroup.yml" pr
  assert_failure
  sed '/cancel-in-progress/d' "$wf/tests.yml" >"$BATS_TEST_TMPDIR/tests-nocancel.yml"
  run cancels_by "$BATS_TEST_TMPDIR/tests-nocancel.yml" ref
  assert_failure
}

# queue_safe <file>...: tests.yml never cancels a merge queue run, and every cache save there and
# in the bats-vendor action that skips a pull request skips a merge queue run too.
# The ui job, off pull requests too, saves no cache.
UI_IF="    if: \${{ !cancelled() && needs.image.result == 'success' && needs.queue-bin.result == 'success' && github.event_name != 'pull_request' && !inputs.fronts-only }}"
queue_safe() {
  grep -qF "cancel-in-progress: \${{ github.ref != 'refs/heads/main' && github.event_name != 'merge_group' }}" "$1" || return 1
  ! grep -h "github.event_name != 'pull_request'" "$@" | grep -E '^ +(- )?if:' | grep -vF "github.event_name != 'merge_group'" | grep -vxF -e "$UI_IF"
}

# run_queue_guard <wf> <queue json> [fails]: queue-guard's step for the queue ref of PR 42 on main, under
# a stub gh that fails its first [fails] reads (0) and then answers from <queue json>, the queue in order
# ([{number, repo, ref}], repo null for a deleted one, ref false for one whose ref the queue deleted):
# each entry's ref gh-readonly-queue/main/pr-<n>-base (the run's own is pr-42-base) heads commit c<n>, the
# compare of main to c42 lists c<n> for each entry up to #42 (c42 itself when #42 is not in the queue)
# with status QG_STATUS (ahead), and pulls/<n> has head.repo.full_name <repo>. sleep logs its seconds.
run_queue_guard() {
  local d=$BATS_TEST_TMPDIR/qg
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]["steps"]
print([s for s in steps if s.get("id") == "guard"][0]["run"])' "$1" >"$d/step.sh"
  jq -c '[.[] | select(.ref != false) | {ref: "refs/heads/gh-readonly-queue/main/pr-\(.number)-base", object: {sha: "c\(.number)"}}]' <<<"$2" >"$d/refs.json"
  jq -c --arg st "${QG_STATUS:-ahead}" '(map(.number) | index(42)) as $i
    | [if $i == null then .[].number, 42 else .[:$i + 1][].number end | {sha: "c\(.)"}]
    | {status: $st, total_commits: length, commits: .}' <<<"$2" >"$d/compare.json"
  jq -c '.[]' <<<"$2" | while read -r e; do
    jq -c '{head: {repo: (if .repo == null then null else {full_name: .repo} end)}}' <<<"$e" >"$d/pull-$(jq -r .number <<<"$e").json"
  done
  echo "${3:-0}" >"$d/fails"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
f=\$(<'$d/fails')
[ "\$f" -eq 0 ] || { echo \$((f - 1)) >'$d/fails'; echo 'HTTP 502' >&2; exit 1; }
echo "gh \$*" >>'$d/calls'
case \$* in
  *'--paginate repos/o/r/git/matching-refs/heads/gh-readonly-queue/main/') cat '$d/refs.json' ;;
  *'repos/o/r/compare/main...c42') cat '$d/compare.json' ;;
  *repos/o/r/pulls/*) p=\${@: -1}; cat "$d/pull-\${p##*/}.json" ;;
  *) echo "unexpected gh \$*" >&2; exit 1 ;;
esac
EOF
  printf '%s\n' '#!/bin/bash' "echo \"sleep \$1\" >&2" >"$d/bin/sleep"
  chmod +x "$d/bin/gh" "$d/bin/sleep"
  (cd "$d" && PATH="$d/bin:$PATH" GITHUB_REPOSITORY=o/r RUNNER_TEMP=$d HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-base \
    HEAD_SHA=c42 BASE_REF=refs/heads/main bash -e step.sh)
}

# guarded_roots <wf>: each root job of tests.yml (one with no needs but queue-guard) needs queue-guard
# and runs only when it did not fail; queue-guard itself runs only on a merge queue run.
guarded_roots() {
  python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
assert jobs["queue-guard"]["if"] == "github.event_name == '"'"'merge_group'"'"'", "queue-guard runs on another event"
bad = [n for n, j in jobs.items() if n != "queue-guard" and (j.get("needs") in (None, "queue-guard", ["queue-guard"]))
       and (j.get("needs") not in ("queue-guard", ["queue-guard"]) or "needs.queue-guard.result != '"'"'failure'"'"'" not in str(j.get("if")))]
assert not bad, "root jobs not behind queue-guard: %s" % bad' "$1"
}

@test "a merge queue run refuses a fork head in its group before any job of the run's code starts (toasty-spindle P4)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # A fork behind #42 is not in its group's code.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r"},{"number":42,"repo":"o/r"},{"number":43,"repo":"f/r"}]'
  assert_success
  assert_output 'merge queue: #42 and the entries ahead of it are this repo'"'"'s branches'
  # The guard reads REST only, never the GraphQL mergeQueue field an Actions token is refused.
  run grep -c graphql "$BATS_TEST_TMPDIR/qg/calls"
  assert_output 0
  run run_queue_guard "$wf" '[{"number":41,"repo":"f/r"},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #41 (f/r)'
  run run_queue_guard "$wf" '[{"number":42,"repo":"f/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #42 (f/r)'
  run run_queue_guard "$wf" '[{"number":41,"repo":null},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #41 (a deleted repo)'
  # A run of a group the queue dropped (its own ref gone, as when an entry ahead left: ar-9445) says the
  # group is stale, before it reads the compare.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'refs/heads/gh-readonly-queue/main/pr-42-base is gone (the queue dropped or merged this group)'
  run grep -c compare "$BATS_TEST_TMPDIR/qg/calls"
  assert_output 0
  # Fail closed: a commit in the group that no queue ref heads (here #41's) runs nothing.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r","ref":false},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'commit c41 in the group heads no queue ref (an entry ahead may have left the queue'
  # A head not ahead of the base (a rebuilt group's stale run) runs nothing either.
  QG_STATUS=diverged run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'is diverged of main (the base moved outside the queue, or the group was rebuilt)'
  # A transient API fault is read again; one that persists fails saying so, never as a fork.
  run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]' 2
  assert_success
  assert_line 'sleep 5'
  assert_line 'sleep 10'
  assert_line --partial 'merge queue: #42 and the entries ahead'
  run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]' 3
  assert_failure
  assert_output --partial 'the queue refs API read failed 3 times, not a fork'
  refute_output --partial 'fork head'
  run guarded_roots "$wf"
  assert_success
  # Negative controls: a root job that does not need the guard, and one that runs past its failure, are each caught.
  sed '/^  image:$/,/^    runs-on:/{/^    needs: queue-guard$/d}' "$wf" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run guarded_roots "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_failure
  assert_output --partial "'image'"
  sed "s/if: \&queue-clear .*/if: \&queue-clear \${{ always() }}/" "$wf" >"$BATS_TEST_TMPDIR/always.yml"
  run guarded_roots "$BATS_TEST_TMPDIR/always.yml"
  assert_failure
}

# run_queue_reap <runs> <live>: queue-guard's dropped-group step for run 1, the queue ref
# gh-readonly-queue/main/pr-42-a, under a stub gh whose run list answers <runs> ("<id> <status> <branch>"
# lines) and logs each cancel, and a stub git whose ls-remote prints each branch of <live> (one a line).
# QR_LIST_FAIL fails the run list read, QR_GIT_FAIL the ls-remote, QR_CANCEL_FAIL=<id> that run's cancel.
run_queue_reap() {
  local d=$BATS_TEST_TMPDIR/qr
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]["steps"]
print([s for s in steps if s.get("name") == "Cancel the runs of dropped groups"][0]["run"])' "$WF" >"$d/step.sh"
  printf '%s\n' "$1" >"$d/runs"
  printf '%s\n' "$2" | sed '/./s|^|sha\trefs/heads/|' >"$d/live"
  touch "$d/calls"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
case \$* in
  'api --paginate repos/o/r/actions/runs?event=merge_group&status='*)
    [ -z "\${QR_LIST_FAIL:-}" ] || exit 1
    s=\${3##*status=} s=\${s%%&*}
    awk -v s="\$s" '\$2 == s { print \$1, \$3 }' '$d/runs' ;;
  'api -X POST repos/o/r/actions/runs/'*/cancel)
    id=\${4%/cancel} id=\${id##*/}
    [ "\$id" != "\${QR_CANCEL_FAIL:-}" ] || exit 1
    echo "cancel \$id" >>'$d/calls' ;;
  *) echo "unexpected gh \$*" >&2; exit 1 ;;
esac
EOF
  cat >"$d/bin/git" <<EOF
#!/bin/bash
[ "\$*" = "ls-remote https://github.com/o/r refs/heads/gh-readonly-queue/*" ] || { echo "unexpected git \$*" >&2; exit 1; }
[ -z "\${QR_GIT_FAIL:-}" ] || exit 128
cat '$d/live'
EOF
  printf '%s\n' '#!/bin/bash' 'shift; exec "$@"' >"$d/bin/timeout"
  chmod +x "$d/bin/gh" "$d/bin/git" "$d/bin/timeout"
  PATH="$d/bin:$PATH" GITHUB_SERVER_URL=https://github.com GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=1 \
    HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-a bash -e "$d/step.sh"
}

# A dropped group's run is not cancelled by GitHub and held the pool's shards for hours (ci.md, the merge queue).
@test "a merge queue run cancels the queued and running runs of dropped groups, never its own or a live group's (ar-9148)" {
  local runs='1 in_progress gh-readonly-queue/main/pr-42-a
2 queued gh-readonly-queue/main/pr-43-b
3 queued gh-readonly-queue/main/pr-41-old
4 in_progress gh-readonly-queue/main/pr-44-old
5 pending gh-readonly-queue/main/pr-45-old'
  local live='gh-readonly-queue/main/pr-42-a
gh-readonly-queue/main/pr-43-b'
  run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'merge queue: cancelled 3 run(s) of dropped groups'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output $'cancel 3\ncancel 4\ncancel 5'
  # Its own run is never cancelled, even on a branch the live read lacks.
  run run_queue_reap '1 in_progress gh-readonly-queue/main/pr-9-gone' "$live"
  assert_success
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  # Inert, and green, when it cannot tell live from dead: its own ref missing, either read failing.
  run run_queue_reap "$runs" 'gh-readonly-queue/main/pr-43-b'
  assert_success
  assert_output --partial "pr-42-a is not among the live queue refs, so no dropped group's run is cancelled"
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  QR_GIT_FAIL=1 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'git ls-remote of the queue refs failed'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  QR_LIST_FAIL=1 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'the merge_group run list read failed'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  # A cancel that fails warns, and the rest still go.
  QR_CANCEL_FAIL=3 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'cancelling run 3 (gh-readonly-queue/main/pr-41-old) failed'
  assert_output --partial 'cancelled 2 run(s)'
  # The step can never redden the guard: it continues on error, runs after a guard failure, and the job may cancel runs.
  run python3 -I -c 'import sys, yaml
j = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]
s = j["steps"][-1]
print(s["name"], s.get("continue-on-error"), s.get("if"), s.get("timeout-minutes"), j["permissions"].get("actions"))' "$WF"
  assert_output 'Cancel the runs of dropped groups True ${{ !cancelled() }} 1 write'
}

@test "the merge queue gate: tests.yml triggers on merge_group, never cancels a queue run, and saves no cache from one but the run's own handoffs (toasty-spindle P4)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml" act="$BATS_TEST_DIRNAME/../../.github/actions/bats-vendor/action.yml"
  run own_triggers "$wf"
  assert_line merge_group
  run sed -n '/^  merge_group:$/,/^  [a-z_]*:$/p' "$wf"
  assert_output --partial 'types: [checks_requested]'
  run queue_safe "$wf" "$act"
  assert_success
  # Negative controls: a cancel on the ref alone, and a cache save that skips only a pull request, are each caught.
  sed "s/ \&\& github.event_name != 'merge_group' }}/ }}/" "$wf" >"$BATS_TEST_TMPDIR/cancels.yml"
  run queue_safe "$BATS_TEST_TMPDIR/cancels.yml" "$act"
  assert_failure
  sed "s/github.event_name != 'pull_request' \&\& github.event_name != 'merge_group' \&\& steps.restore/github.event_name != 'pull_request' \&\& steps.restore/" "$act" >"$BATS_TEST_TMPDIR/act.yml"
  run queue_safe "$wf" "$BATS_TEST_TMPDIR/act.yml"
  assert_failure
}

# home_in_queue <wf>: each job of a merge queue run that could take a home runner, one a line: its runs-on
# names a repo variable with no merge_group test before it, or an image job output that is not empty there.
# On a hosted runner the registry steps are skipped (test-image, its reg step), so those outputs are empty.
home_in_queue() {
  python3 -I -c 'import re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
refs = r"steps\.(editors|rust|full)\.outputs\.ref != "
for name, j in jobs.items():
    if "github.event_name != \x27merge_group\x27" in str(j.get("if", "")):
        continue
    on = str(j.get("runs-on") or j.get("with", {}).get("runs-on", ""))
    bad = [v for v in re.findall(r"vars\.LINUX_RUNNER\w*", on)
           if not re.search(r"github\.event_name != \x27merge_group\x27 && \([^()]*\) && " + re.escape(v), on)]
    for out in re.findall(r"needs\.image\.outputs\.([\w-]+)", on):
        if not re.search(refs, jobs["image"]["outputs"][out]):
            bad.append(out)
    if bad:
        print(name)' "$1"
}

@test "no merge queue job takes a home runner, so a stopped home cluster never holds a merge (ar-1304)" {
  run home_in_queue "$WF"
  assert_success
  assert_output ''
  run grep -cE "^ +if: .*runner\.environment == 'self-hosted' && inputs\.registry != ''" "$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  assert_output 1
  # Negative control: the pool choice as it was sends the gate and each job on the anchor home again.
  sed "s/github.event_name != 'merge_group' && (github.event_name != 'pull_request' ||/(github.event_name != 'pull_request' ||/" "$WF" >"$BATS_TEST_TMPDIR/home.yml"
  run home_in_queue "$BATS_TEST_TMPDIR/home.yml"
  assert_line gate
  assert_line image
  assert_line ui
  assert_line skills
}

# own_triggers <file>: the event names under the workflow's top-level on:, one per line.
own_triggers() { sed -n '/^on:$/,/^[a-z]/{s/^  \([a-z_]*\):.*/\1/p}' "$1"; }

@test "gate guard runs on pull_request in this public repo: GitHub blocks pull_request_target there, every run a startup_failure (ar-7916)" {
  local gg="$BATS_TEST_DIRNAME/../../.github/workflows/gate-guard.yml"
  run own_triggers "$gg"
  assert_line pull_request
  assert_line workflow_call
  refute_line pull_request_target
  # The docs check re-runs on a body edit only while edited stays in the types.
  run sed -n '/^  pull_request:$/,/^  [a-z_]*:$/p' "$gg"
  assert_output --regexp 'types: \[[^]]*edited'
  # Negative control: the trigger before the fix is caught.
  sed 's/^  pull_request:$/  pull_request_target:/' "$gg" >"$BATS_TEST_TMPDIR/prt.yml"
  run own_triggers "$BATS_TEST_TMPDIR/prt.yml"
  assert_line pull_request_target
  refute_line pull_request
}

@test "the hosted image seeder builds the image kinds the hosted and merge queue jobs load, on main, never on a pull request" {
  local seed="$BATS_TEST_DIRNAME/../../.github/workflows/hosted-image.yml" want got
  # A seeder on another set saves keys no job asks for.
  want=$(python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"].values()
kinds = {j["env"]["TEST_IMAGE_KIND"] for j in jobs if "TEST_IMAGE_KIND" in j.get("env", {})}
print(*sorted(k for k in kinds if "${{" not in k), "")' "$WF")
  got=$(sed -nE 's/^ *kind: \[(.*)\]$/\1/p' "$seed" | tr -d ' ' | tr ',' '\n' | sort -u | tr '\n' ' ')
  [ -n "$want" ] && [ "$got" = "$want" ] || { echo "seeder kinds '$got', hosted jobs' kinds '$want'"; return 1; }
  grep -qx '      TEST_IMAGE_KIND: ${{ matrix.kind }}' "$seed" || { echo "seeder env is not the matrix kind"; return 1; }
  # A pull_request trigger would run a fork's code with this job's cache write.
  run grep -nE '^\s*pull_request(_target)?:' "$seed"
  assert_failure
  run grep -nE 'branches: \[main\]' "$seed"
  assert_success
  # Each merge would cancel the cold build before its save, so main never got a copy.
  run grep -nE 'cancel-in-progress: true' "$seed"
  assert_failure
  # Negative control: a seeder that leaves the editors kind out is not the hosted jobs' set.
  sed 's/kind: \[editors, /kind: [/' "$seed" >"$BATS_TEST_TMPDIR/no-editors.yml"
  got=$(sed -nE 's/^ *kind: \[(.*)\]$/\1/p' "$BATS_TEST_TMPDIR/no-editors.yml" | tr -d ' ' | tr ',' '\n' | sort -u | tr '\n' ' ')
  [ "$got" != "$want" ] || fail "a seeder without the editors kind passed"
}

@test "a job container's registry password is never empty, so a fork's run (no secrets) passes Set up job (ar-9090)" {
  # One credentials block (the anchor) that every job container reuses.
  run grep -cE '^ +credentials:$' "$WF"
  assert_output 0
  run grep -cE '^ +credentials: &registry-login$' "$WF"
  assert_output 1
  [ "$(grep -cE '^ +credentials: \*registry-login$' "$WF")" -ge 2 ] || fail "want the other job containers (queue-bin-base, ui, rust, fail-before) on the anchor"
  # An empty password is "Unexpected value" at template time; the fallback keeps it non-empty.
  run grep -cE '^ +password: ' "$WF"
  assert_output 1
  run grep -cE "^ +password: \\\$\{\{ secrets\.CI_REGISTRY_PASSWORD \|\| '[^']+' \}\}\$" "$WF"
  assert_output 1
}

# run_group_alive <job> <git rc>: <job>'s first step, the merge queue's dead-group check, under a stub git
# that logs its arguments and exits <git rc>. Exit 3 with a reason when the job's first step is not that check.
run_group_alive() {
  local d=$BATS_TEST_TMPDIR/ga
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
s = yaml.safe_load(open(sys.argv[1]))["jobs"][sys.argv[2]]["steps"][0]
ok = s.get("if") == "github.event_name == '"'"'merge_group'"'"'" and s.get("env", {}).get("HEAD_REF") == "${{ github.event.merge_group.head_ref }}"
print(s["run"] if ok else "echo \"%s: the first step is %s, not the merge group check\"; exit 3" % (sys.argv[2], s.get("name") or s.get("uses")))' "$WF" "$1" >"$d/step.sh"
  printf '%s\n' '#!/bin/bash' "echo \"git \$*\" >>'$d/calls'" "exit $2" >"$d/bin/git"
  printf '%s\n' '#!/bin/bash' 'shift; exec "$@"' >"$d/bin/timeout"
  chmod +x "$d/bin/git" "$d/bin/timeout"
  PATH="$d/bin:$PATH" GITHUB_SERVER_URL=https://github.com GITHUB_REPOSITORY=o/r HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-abc123 bash -e "$d/step.sh"
}

# A queue run whose group was dropped or rebuilt is not cancelled, and its queued jobs held the pool (ci.md, the merge queue).
@test "a merge queue run's late jobs fail at their first step once the group's ref is gone, and run on any other git answer (ar-9105)" {
  local job
  # The jobs that carry the check: each one that can start after the group is dropped. Adding or dropping one is deliberate.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
print(" ".join(n for n, j in jobs.items() if any(s.get("name") == "The merge group is still in the queue" for s in j.get("steps", []))))' "$WF"
  assert_output 'fast ui rust queue-bin-save lint'
  for job in fast ui rust queue-bin-save lint; do
    run run_group_alive "$job" 2
    assert_failure 1
    assert_output --partial 'refs/heads/gh-readonly-queue/main/pr-42-abc123 is gone'
    run cat "$BATS_TEST_TMPDIR/ga/calls"
    assert_output 'git ls-remote --exit-code https://github.com/o/r refs/heads/gh-readonly-queue/main/pr-42-abc123'
    run run_group_alive "$job" 0
    assert_success
    assert_output ''
    # A network fault or a timeout never fails a live group: the job runs.
    run run_group_alive "$job" 124
    assert_success
    assert_output --partial 'git ls-remote exited 124'
  done
}

# A step that runs repo code after a checkout, under !cancelled() or always(), runs after a red
# checkout too, on the workspace the action emptied: tests/docker.sh was missing and the step ended
# exit 127 under "Executing the custom container implementation failed", which hid the checkout
# (run 50422650350, ar-10595). Each such step names a step outcome, the checkout's or one that follows it.
after_checkout_unguarded() {
  python3 -I -c 'import sys, yaml
for name, job in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    cid = None
    for step in job.get("steps", []):
        if str(step.get("uses", "")).startswith("actions/checkout@"):
            cid = step.get("id") or "<no id>"
            continue
        cond = str(step.get("if", ""))
        if cid and ("run" in step or str(step.get("uses", "")).startswith("./")) and ("!cancelled()" in cond or "always()" in cond or "failure()" in cond) and ".outcome ==" not in cond:
            print("%s: %s" % (name, step.get("name", step["run"][:40])))' "$1"
}

@test "tests.yml: no step runs repo code after a failed checkout under !cancelled() without naming its outcome" {
  run after_checkout_unguarded "$WF"
  assert_success
  assert_output ''
  # Negative control: the lint job's steps with their guard dropped are named.
  sed "s/ \&\& (steps.checkout.outcome == .*) }}/ }}/" "$WF" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run after_checkout_unguarded "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_success
  assert_output --partial 'secret scan (gitleaks)'
}

# bash_entry_calls <dir>: each workflow or action line under <dir> that runs the bash file behind a
# front whose .local/bin link points into target/release. The binary answers the native verbs and
# hands the rest to that file, so the file alone answers a native verb with its usage and exit 2.
bash_entry_calls() {
  local root="$BATS_TEST_DIRNAME/../.." link name re=''
  for link in "$root"/.local/bin/*; do
    [[ $(readlink "$link") == ../src/target/release/* ]] || continue
    name=${link##*/}
    re+="${re:+|}\\.local/src/[a-z-]+/$name( |\$)"
  done
  [ -n "$re" ] || { echo "no .local/bin link points into target/release"; return 2; }
  grep -rnE "$re" "$1" | grep -vE '^[^:]+:[0-9]+: *#'
  return 0
}

@test "a workflow runs a native front by its .local/bin link, never the bash entry behind it (ar-12136)" {
  run bash_entry_calls "$BATS_TEST_DIRNAME/../../.github"
  assert_success
  assert_output ''
  # Negative control: the private overlay's ledger call before the fix is named.
  mkdir -p "$BATS_TEST_TMPDIR/wf"
  printf '%s\n' '      - run: |' '          rc=0; public/.local/src/fleet-bench/fleet-bench ledger --check || rc=$?' >"$BATS_TEST_TMPDIR/wf/ledger.yml"
  run bash_entry_calls "$BATS_TEST_TMPDIR/wf"
  assert_output --partial 'fleet-bench/fleet-bench ledger --check'
}

# The manifest queue-bin uploads sums the fleet-bin artifact only; test-bin (notes, agent-panel) has none, and a
# download that demanded it came back "short" on every shard (ar-11786, run 52910890350).
@test "queue-bin checks the download against the manifest only for fleet-bin" {
  cd "$BATS_TEST_DIRNAME/../.."
  run grep -F "manifest: \${{ inputs.name == 'fleet-bin' && 'fleet-bin.sha256'" .github/actions/queue-bin/action.yml
  assert_success
}
