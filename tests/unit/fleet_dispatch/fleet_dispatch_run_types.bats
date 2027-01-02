#!/usr/bin/env bats
# fleet-dispatch run-type profiles (ar-3979): .config/fleet-dispatch/run-types.json holds one profile per
# run type, fleet's src/runtypes checks it (`fleet-dispatch store run-types-check`) and fails loudly, and
# docs/run-type-inventory.md lists every branch on a run type, checked here against the code. One of the
# tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in fleet_dispatch/common.bash.

load 'common'

FD_SRC=.local/src/fleet-dispatch
INV=$FD_SRC/docs/run-type-inventory.md

# profile_file <jq filter> -- the repo's profile file passed through the filter, made the one the loader reads
profile_file() {
  jq "$1" "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$BATS_TEST_TMPDIR/rt.json" || return 1
  export DISPATCH_RUN_TYPES="$BATS_TEST_TMPDIR/rt.json"
}

# run_types_check -- the profile check on DISPATCH_RUN_TYPES, as the entry's reap pass calls it (entry.rs reap_pass)
run_types_check() { "$REPO_ROOT/.local/bin/fleet-dispatch" store run-types-check --run-types "$DISPATCH_RUN_TYPES"; }
# run_type_of <agent> -- the run type that watches the agent, as the reap's run_label (fleet src/dispatch/settle.rs) asks it
run_type_of() { "$REPO_ROOT/.local/bin/fleet-dispatch" store run-type-of --run-types "$DISPATCH_RUN_TYPES" --harnesses "${HARNESSES:-/nonexistent}" -- "$1"; }

# liveness <agent> -> the liveness of the run type that watches the agent: panel, process or none (closers.rs run-liveness)
liveness() { dispatch_store run-liveness --harnesses "$HARNESSES" --run-types "$DISPATCH_RUN_TYPES" -- "$1"; }
# process_live <slug> <agent> -- exit 0 while the item's run holds a process (closers.rs process-run-live)
process_live() { dispatch_store process-run-live --harnesses "$HARNESSES" --run-types "$DISPATCH_RUN_TYPES" --proc "$DISPATCH_PROC" -- "$1" "$2"; }

real_file() { export DISPATCH_RUN_TYPES="$REPO_ROOT/.config/fleet-dispatch/run-types.json"; }

# table <heading> -> "file<TAB>function" for each row of that section of the inventory doc
table() {
  awk -v h="## $1" '/^## / { on = ($0 == h) } on && /^\| `/ { split($0, c, "`"); print c[2] "\t" c[4] }' "$REPO_ROOT/$INV"
}

# hits <file> -> the functions of the file with a non-comment line matching the inventory's pattern, one a line,
# "(top)" for a line outside any function
hits() {
  RE=$(sed -n '/^```run-type-regex/,/^```/p' "$REPO_ROOT/$INV" | sed '1d;$d') awk '
    BEGIN { re = ENVIRON["RE"]; fn = "(top)" }
    /^[a-zA-Z_][a-zA-Z0-9_]*\(\) *\{/ { fn = $1; sub(/\(\).*/, "", fn) }
    /^[[:space:]]*#/ { next }
    tolower($0) ~ re { print fn }
    /^}/ { fn = "(top)" }' "$1" | sort -u
}

fd_files() { (cd "$REPO_ROOT" && ls $FD_SRC/fleet-dispatch $FD_SRC/lib/*.sh $FD_SRC/*.sh); }

# The faults the check names and the type each harness takes are Rust tests (fleet src/runtypes/check.rs, mod.rs).
@test "run-types-check and run-type-of: each answers by its exit code, a fault or an unknown harness said on stderr" {
  real_file
  run run_types_check
  assert_success
  run run_type_of ""; assert_success; assert_output claude
  run run_type_of ocfree; assert_success; assert_output ocfree
  run run_type_of nonesuch; assert_failure; assert_output --partial "no run type takes harness 'nonesuch'"
  profile_file '.run_types.codex.speed = 1'
  run run_types_check; assert_failure; assert_output --partial 'run-types: codex: field speed is not in the schema'
  run run_type_of ocfree; assert_failure; assert_output --partial 'fails its check'
}

@test "profiles: the real harness map's every harness is in exactly one profile (skipped where the private overlay is absent)" {
  local map="${HARNESS_CONTRACT_MAP:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private/.config/agentctl/harnesses.json}"
  [ -r "$map" ] || skip "no harness map at $map"
  real_file
  run jq -nr --slurpfile m "$map" --slurpfile p "$DISPATCH_RUN_TYPES" '
    ($m[0].harnesses | keys) as $h | [$p[0].run_types[].harnesses[]] as $d
    | ($h - $d | map("harness \(.) is in no profile")[]), ($d - $h - ["claude"] | map("profile names harness \(.), which the map lacks")[])'
  assert_success
  assert_output ""
}

@test "inventory: every row names a file that holds its function, and the doc is plain ASCII" {
  local f fn pat
  while IFS=$'\t' read -r f fn; do
    [ -e "$REPO_ROOT/$f" ] || { echo "no file $f"; return 1; }
    case "$fn" in
      "(top)") ;;
      "*") ;;
      *"*") pat="^${fn//\*/[A-Za-z0-9_]*}\\(\\)"; grep -qE "$pat" "$REPO_ROOT/$f" || { echo "$f has no function $fn"; return 1; } ;;
      *) case "$f" in *.rs) pat="^ *(pub(\\([a-z]+\\))? )?fn $fn\\b" ;; *) pat="^$fn\\(\\)" ;; esac
         grep -qE "$pat" "$REPO_ROOT/$f" || { echo "$f has no function $fn"; return 1; } ;;
    esac
  done < <(table fleet-dispatch; table 'Other readers')
  run grep -nP '[^\x00-\x7F]' "$REPO_ROOT/$INV" "$REPO_ROOT/.local/src/agent-run/docs/run-types.md"
  assert_failure
}

@test "inventory: no fleet-dispatch function with a run-type hit is missing from the table, and no (top) row lacks its hit" {
  local f fn t=$BATS_TEST_TMPDIR/table.tsv missing=''
  table fleet-dispatch > "$t"
  [ -s "$t" ]
  for f in $(fd_files); do
    while IFS= read -r fn; do
      grep -qxF "$f"$'\t'"$fn" "$t" || grep -qxF "$f"$'\t*' "$t" || missing+="$f $fn"$'\n'
    done < <(hits "$REPO_ROOT/$f")
  done
  [ -z "$missing" ] || { printf 'run-type branch with no inventory row (add one to %s):\n%s' "$INV" "$missing"; return 1; }
  while IFS=$'\t' read -r f fn; do
    [ "$fn" = "(top)" ] || continue
    grep -qxF '(top)' <<<"$(hits "$REPO_ROOT/$f")" || { echo "$f has a (top) row and no top-level hit"; return 1; }
  done < "$t"
}

@test "inventory: the scan finds a branch a fake function adds (negative control)" {
  local f=$BATS_TEST_TMPDIR/fake.sh
  printf 'plain() {\n  echo hello\n}\nbranchy() {\n  [ "$1" = codex ] && echo yes\n}\n# codex in a comment\n' > "$f"
  run hits "$f"
  assert_success
  assert_output branchy
}

@test "profiles: the real harness map's end_classifier of each harness is its run type's (skipped where the private overlay is absent)" {
  # claude's map entry states none (ar-6693), so it takes its profile's (fleet-dispatch item-end, runend.rs classifier); any other entry states its own
  local map="${HARNESS_CONTRACT_MAP:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private/.config/agentctl/harnesses.json}"
  [ -r "$map" ] || skip "no harness map at $map"
  real_file
  run jq -nr --slurpfile m "$map" --slurpfile p "$DISPATCH_RUN_TYPES" '
    $p[0].run_types | to_entries[] | .key as $t | .value as $v | $v.harnesses[]
    | . as $h | select($m[0].harnesses[$h] != null)
    | ($m[0].harnesses[$h].end_classifier // (if $h == "claude" then $v.end_classifier else "none" end)) as $c
    | select($c != $v.end_classifier)
    | "\($h): the map says \($c), profile \($t) says \($v.end_classifier)"'
  assert_success
  assert_output ""
}

@test "a profile file that fails its check: the ready probe says why (ar-3937 review)" {
  profile_file '.run_types.codex.process_match = ""'
  # harness-ready loads the profiles itself: a file it cannot load leaves no probe to run, and it says so
  harness_ready
  profile_file 'del(.run_types)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready codex
  assert_output "codex: $DISPATCH_RUN_TYPES fails its check, so no run type's ready probe can be read"
}

@test "watch and ready: a run type that exists only as a profile is probed and watched with no code edit (ar-3937)" {
  harness_ready
  HARNESSES=$DISPATCH_HARNESSES
  harness_set '.harnesses.wombat = {source: "codex", headless: true, timeout_min: 60, models: {w: "wombat-1"}}'
  profile_file '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "process", process_match: "agent-wombat go",
    ready_probe: {tools: ["agent-wombat"], cmd: ["wombat", "check"], timeout: 5, sandboxed: false, tools_missing: "agent-wombat is not on PATH", no_answer: "wombat check did not answer in 5s", failed: "wombat is unwell (rc {rc})", models: null},
    judged_by: "none", end_classifier: "none", outside_ends: []}'
  run run_types_check; assert_success
  # ready: the profile's tool, then its command, bounded, each with the profile's own message
  ready() { run "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready wombat; }
  ready; assert_output "wombat: agent-wombat is not on PATH"
  stub agent-wombat 'exit 0'
  stub wombat '[ "$*" = check ] || exit 9; exit "$(cat "$NOTES_FIXTURE/wombat.rc" 2>/dev/null || echo 0)"'
  ready; assert_output wombat
  echo 3 > "$NOTES_FIXTURE/wombat.rc"
  ready; assert_output "wombat: wombat is unwell (rc 3)"
  echo 124 > "$NOTES_FIXTURE/wombat.rc"
  ready; assert_output "wombat: wombat check did not answer in 5s"
  # watch: its process, matched by the profile's pattern and the item's environment
  export DISPATCH_PROC="$SANDBOX/proc"
  mkdir -p "$DISPATCH_PROC/4001"; printf 'AGENT_QUEUE_ITEM=w1\0' > "$DISPATCH_PROC/4001/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-wombat go\" ] || exit 2; echo 4001"
  run process_live w1 wombat; assert_success
  run process_live w2 wombat; assert_failure
  # the reap's process witness reads a process run type alone (settle.rs process_gone)
  run liveness wombat; assert_output process
  run liveness claude; assert_output panel   # a panel run type is no process witness
  # the same profile with no probe: nothing more is asked of a worker for it (negative control)
  profile_file '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "none", process_match: "", ready_probe: null, judged_by: "none", end_classifier: "none", outside_ends: []}'
  run run_types_check; assert_success
  ready; assert_output --partial "wombat: it is neither codex, agy nor an opencode harness"
  run liveness wombat; assert_output none
}
