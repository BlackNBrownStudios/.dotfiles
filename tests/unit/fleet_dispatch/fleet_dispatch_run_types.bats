#!/usr/bin/env bats
# fleet-dispatch run-type profiles (ar-3979): .config/fleet-dispatch/run-types.json holds one profile per
# run type, run-types.sh loads it and fails loudly, `fleet-dispatch profiles` prints it, and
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

@test "profiles: one line per run type, and the seven the epic names are among them" {
  real_file
  run "$REPO_ROOT/.local/bin/fleet-dispatch" profiles
  assert_success
  assert_equal "${#lines[@]}" "$(jq '.run_types | length' "$DISPATCH_RUN_TYPES")"
  for t in claude codex opencode nim ocfree canary trainee raw; do assert_output --regexp "(^|"$'\n'")$t"$'\t'; done
}

@test "profiles: every run type has every schema field, and every enum value is one the schema lists" {
  real_file
  run jq -r '.schema as $s | .run_types | to_entries[] | .key as $k | .value as $p
    | ($s.fields[] | . as $f | select($p | has($f) | not) | "\($k) lacks \($f)"),
      (($p | keys) - $s.fields | .[] | "\($k) has an extra \(.)"),
      (["kind", "liveness", "judged_by"][] as $e | select(($s[$e] | index($p[$e])) == null) | "\($k) \($e) is off the enum")' "$DISPATCH_RUN_TYPES"
  assert_success
  assert_output ""
}

@test "profiles: the real file passes the loader's check, and --json is its run_types" {
  real_file
  run run_types_check
  assert_success
  run "$REPO_ROOT/.local/bin/fleet-dispatch" profiles --json
  assert_success
  assert_equal "$(jq -S . <<<"$output")" "$(jq -S .run_types "$DISPATCH_RUN_TYPES")"
}

@test "profiles: a profile missing a field fails and names the run type and the field (negative control)" {
  profile_file 'del(.run_types.codex.liveness)'
  run run_types_check
  assert_failure
  assert_output --partial 'codex: missing field liveness'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" profiles
  assert_failure
  refute_output --partial $'codex\t'
}

@test "profiles: an extra field, a value off its enum, a false default dropped, or a bad filter each fail" {
  profile_file '.run_types.codex.speed = 1'
  run run_types_check; assert_failure; assert_output --partial 'codex: field speed is not in the schema'
  profile_file '.run_types.codex.judged_by = "vibes"'
  run run_types_check; assert_failure; assert_output --partial 'codex: judged_by "vibes" is not one of'
  profile_file 'del(.run_types.codex.default)'
  run run_types_check; assert_failure; assert_output --partial 'codex: missing field default'
  profile_file '.run_types.canary.item_match = "select(.from =="'
  run run_types_check; assert_failure; assert_output --partial 'canary: item_match is not a jq filter'
}

@test "profiles: a kind that disagrees with its fields, a string for harnesses and a filter that closes its def each fail with their own message" {
  profile_file '.run_types.codex.harnesses = "codex"'
  run run_types_check; assert_failure; assert_output --partial 'codex: harnesses is not a list'; refute_output --partial 'not valid JSON'
  profile_file '.run_types.claude.kind = "mode"'
  run run_types_check; assert_failure; assert_output --partial 'claude: the default profile must be a harness type'
  profile_file '.run_types.canary.item_match = ""'
  run run_types_check; assert_failure; assert_output --partial 'canary: a mode needs an item_match'
  profile_file '.run_types.codex.item_match = ".agent == \"codex\""'
  run run_types_check; assert_failure; assert_output --partial 'codex: a harness type has no item_match'
  profile_file '.run_types.canary.item_match = "1; def g: 2"'
  run run_types_check; assert_failure; assert_output --partial 'canary: item_match is not a jq filter'
  profile_file '.run_types.canary.item_match = "(.from // \"\") == \"can\\\\ary\""'
  run run_types_check; assert_success
}

@test "profiles: a harness in two profiles, no default profile and two default profiles fail" {
  profile_file '.run_types.nim.harnesses += ["codex"]'
  run run_types_check; assert_failure; assert_output --partial 'harness codex is in two profiles'
  profile_file '.run_types.claude.default = false'
  run run_types_check; assert_failure; assert_output --partial '0 default profiles, want 1'
  profile_file '.run_types.codex.default = true'
  run run_types_check; assert_failure; assert_output --partial '2 default profiles, want 1'
}

@test "profiles: a missing file and a file that is not JSON fail, each saying which" {
  export DISPATCH_RUN_TYPES="$BATS_TEST_TMPDIR/none.json"
  run run_types_check; assert_failure; assert_output --partial "no profile file at $DISPATCH_RUN_TYPES"
  echo '{"run_types": ' > "$BATS_TEST_TMPDIR/bad.json"
  export DISPATCH_RUN_TYPES="$BATS_TEST_TMPDIR/bad.json"
  run run_types_check; assert_failure; assert_output --partial 'is not valid JSON'
}

@test "loader: an unknown run type, field or harness is an error that lists the valid names, never an empty answer" {
  real_file
  run run_type_get nonesuch; assert_failure; assert_output --partial "unknown run type 'nonesuch' (have: claude"
  run run_type_get codex speed; assert_failure; assert_output --partial "'speed' is not a profile field (have: kind"
  run run_type_of_harness nonesuch; assert_failure; assert_output --partial "no run type takes harness 'nonesuch'"
  run run_type_get codex judged_by; assert_success; assert_output end_classifier
  run run_type_get opencode harnesses; assert_success; assert_output '["opencode","opencode-go"]'
  run run_type_of_harness ocfree; assert_success; assert_output ocfree
  run run_type_of_harness ""; assert_success; assert_output claude
}

@test "loader: a run type that exists only as a profile is found with no code edit" {
  profile_file '.run_types.zeta = {kind: "harness", harnesses: ["zeta-h"], default: false, item_match: "", liveness: "none", process_match: "", ready_probe: null, judged_by: "end_classifier", end_classifier: "claude", outside_ends: []}'
  run run_types_check; assert_success
  run run_type_of_harness zeta-h; assert_success; assert_output zeta
  run run_type_names; assert_success; assert_output --partial zeta
  run "$REPO_ROOT/.local/bin/fleet-dispatch" profiles; assert_success; assert_output --partial $'zeta\tharness\tharnesses=zeta-h'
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
    hits "$REPO_ROOT/$f" | grep -qxF '(top)' || { echo "$f has a (top) row and no top-level hit"; return 1; }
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
  # claude's map entry states none (ar-6693), so it takes its profile's (harness_end_classifier); any other entry states its own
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

@test "profiles: every outside_ends value is an end reason, and a bad end_classifier or outside_ends fails the check (negative controls)" {
  real_file
  run jq -r '.run_types[].outside_ends[]' "$DISPATCH_RUN_TYPES"
  for e in $output; do case " $(. "$REPO_ROOT/.local/lib/end-reasons.sh"; echo "$END_REASONS") " in *" $e "*) ;; *) fail "$e is no END_REASONS value" ;; esac; done
  profile_file '.run_types.codex.end_classifier = "vibes"'
  run run_types_check; assert_failure; assert_output --partial "codex: end_classifier \"vibes\" is not one of"
  profile_file '.run_types.canary.outside_ends = "limit"'
  run run_types_check; assert_failure; assert_output --partial "canary: outside_ends is not a list of end reasons"
  profile_file 'del(.run_types.canary.outside_ends)'
  run run_types_check; assert_failure; assert_output --partial "canary: missing field outside_ends"
}

@test "readers: a mode is found by its item_match, its ends come from its profile, and a type that exists only as a profile needs no code edit" {
  profile_file '.run_types.wombat = {kind: "mode", harnesses: [], default: false, item_match: "(.wombat // \"\") != \"\"", liveness: "none", process_match: "", ready_probe: null, judged_by: "pr", end_classifier: "none", outside_ends: ["limit"]}'
  run run_types_check; assert_success
  run run_type_item_mode '{"wombat":"w1"}'; assert_success; assert_output wombat
  run run_type_item_mode '{"from":"canary"}'; assert_success; assert_output canary
  run run_type_item_mode '{"agent":"codex"}'; assert_success; assert_output ""
  run run_type_item_outside_end '{"wombat":"w1"}' limit; assert_success
  run run_type_item_outside_end '{"wombat":"w1"}' provider; assert_failure
  run run_type_item_outside_end '{"agent":"codex"}' limit; assert_failure
  run run_type_by_judge pr; assert_success; assert_output claude-cloud   # the first type with that judge
  run run_type_by_judge nobody; assert_failure; assert_output --partial "no run type is judged by 'nobody'"
  run run_type_end_classifier claude; assert_success; assert_output claude
  run run_type_end_classifier opencode-go; assert_success; assert_output opencode
}

@test "readers: the canary and the trainee end outside the model on the ends the code listed before, and no harness type does" {
  real_file
  for e in refused limit provider cut handoff timeout; do
    run run_type_outside_end canary "$e"; assert_success
    run run_type_outside_end trainee "$e"; assert_success
  done
  run run_type_outside_end canary stopped; assert_failure
  run run_type_outside_end codex limit; assert_failure
  run run_type_outside_end nosuch limit; assert_failure 2   # cannot tell: never read as "not outside"
  profile_file '.run_types.canary.outside_ends = "limit"'
  run run_type_outside_end canary limit; assert_failure 2
  run jq -r '[.run_types[] | select(.kind != "mode") | .outside_ends | length] | add' "$DISPATCH_RUN_TYPES"; assert_output 0
}

@test "liveness: panel, process and none come from the harness's run type, a launcher stands in for a map entry no profile names, and an unprofiled harness has none" {
  real_file
  for h in claude claude-lazer lazer-reserve; do run_liveness "$h" lv; assert_equal "$lv" panel; done
  run_liveness '' lv; assert_equal "$lv" panel   # no agent is the default run type
  run_liveness codex lv; assert_equal "$lv" process
  run_liveness opencode-go lv; assert_equal "$lv" none
  run_liveness claude-cloud lv; assert_equal "$lv" none
  run_liveness nobody-h lv; assert_equal "$lv" none
  run run_type_process_match codex; assert_output 'agent-codex (run|resume)'
  run run_type_process_match claude; assert_success; assert_output ''
  # a map entry no profile names takes its launcher's profile
  harness_ready
  HARNESSES=$DISPATCH_HARNESSES
  harness_set '.harnesses.gotrain = {launcher: "codex", source: "codex", timeout_min: 60, models: {x: "y"}}'
  run_liveness gotrain lv; assert_equal "$lv" process
}

@test "liveness: a bad profile file leaves a run with no witness, said on stderr, never a guess" {
  profile_file '.run_types.codex.process_match = ""'
  run_liveness codex lv 2>"$BATS_TEST_TMPDIR/err"
  assert_equal "$lv" none
  grep -q "process liveness needs a process_match" "$BATS_TEST_TMPDIR/err"
}

@test "profiles: process_match and ready_probe each fail the check on their own faults (negative controls)" {
  real_file
  profile_file '.run_types.codex.process_match = ""'
  run run_types_check; assert_failure; assert_output --partial "codex: process liveness needs a process_match"
  profile_file '.run_types.claude.process_match = "agent-x"'
  run run_types_check; assert_failure; assert_output --partial "claude: only process liveness has a process_match"
  profile_file '.run_types.codex.ready_probe.timeout = 0'
  run run_types_check; assert_failure; assert_output --partial "codex: ready_probe.timeout is not a positive number of seconds"
  profile_file 'del(.run_types.agy.ready_probe.cmd)'
  run run_types_check; assert_failure; assert_output --partial "agy: ready_probe lacks cmd"
  profile_file '.run_types.agy.ready_probe.failed = ""'
  run run_types_check; assert_failure; assert_output --partial "agy: ready_probe.failed is not a message"
  profile_file 'del(.run_types.codex.ready_probe.models)'
  run run_types_check; assert_failure; assert_output --partial "codex: ready_probe lacks models"
  profile_file '.run_types.agy.ready_probe.models.cmd = []'
  run run_types_check; assert_failure; assert_output --partial "agy: ready_probe.models.cmd is not a non-empty argv"
  profile_file '.run_types.agy.ready_probe.models.unknown = ""'
  run run_types_check; assert_failure; assert_output --partial "agy: ready_probe.models.unknown is not a message"
  profile_file '.run_types.agy.ready_probe.models = "agy models"'
  run run_types_check; assert_failure; assert_output --partial "agy: ready_probe.models is not null or an object"
  profile_file '.run_types.codex.ready_probe = "login"'
  run run_types_check; assert_failure; assert_output --partial "codex: ready_probe is not null or an object"
  profile_file '.run_types.codex.process_match = "agent-codex (run"'
  run run_types_check; assert_failure; assert_output --partial "codex: process_match is not an extended regex"
}

@test "a profile file that fails its check: said once, a process run reads live, and the ready probe says why (ar-3937 review)" {
  profile_file '.run_types.codex.process_match = ""'
  run_types_ok 2>"$BATS_TEST_TMPDIR/err1" || true
  run_types_ok 2>"$BATS_TEST_TMPDIR/err2" || true
  [ -s "$BATS_TEST_TMPDIR/err1" ]
  [ ! -s "$BATS_TEST_TMPDIR/err2" ]
  # pgrep is not reached: cannot tell is live, so a second run is not started beside it
  process_run_live some-item codex
  harness_ready
  HARNESSES=$DISPATCH_HARNESSES
  run harness_ready_why codex
  assert_failure; assert_output --partial "fails its check"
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
  run harness_ready_why wombat; assert_failure; assert_output "agent-wombat is not on PATH"
  stub agent-wombat 'exit 0'
  stub wombat '[ "$*" = check ] || exit 9; exit "$(cat "$NOTES_FIXTURE/wombat.rc" 2>/dev/null || echo 0)"'
  run harness_ready_why wombat; assert_success; assert_output ''
  echo 3 > "$NOTES_FIXTURE/wombat.rc"
  run harness_ready_why wombat; assert_failure; assert_output "wombat is unwell (rc 3)"
  echo 124 > "$NOTES_FIXTURE/wombat.rc"
  run harness_ready_why wombat; assert_failure; assert_output "wombat check did not answer in 5s"
  # watch: its process, matched by the profile's pattern and the item's environment
  export DISPATCH_PROC="$SANDBOX/proc"
  mkdir -p "$DISPATCH_PROC/4001"; printf 'AGENT_QUEUE_ITEM=w1\0' > "$DISPATCH_PROC/4001/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-wombat go\" ] || exit 2; echo 4001"
  run process_run_live w1 wombat; assert_success
  run process_run_live w2 wombat; assert_failure
  run process_gone w2 wombat 2020-01-01T00:00:00Z; assert_success
  run process_gone w1 wombat 2020-01-01T00:00:00Z; assert_failure
  run process_gone w2 claude 2020-01-01T00:00:00Z; assert_failure   # a panel run type is no process witness
  # the same profile with no probe: nothing more is asked of a worker for it (negative control)
  profile_file '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "none", process_match: "", ready_probe: null, judged_by: "none", end_classifier: "none", outside_ends: []}'
  run run_types_check; assert_success
  run harness_ready_why wombat; assert_failure; assert_output --partial "neither codex, agy nor an opencode harness"
  run process_gone w2 wombat 2020-01-01T00:00:00Z; assert_failure
}
