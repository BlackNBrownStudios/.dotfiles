#!/usr/bin/env bats
# A workflow that checks this repo out text only drops the fonts and images, most of the tree's bytes:
# a pool pod fetching them with the rest of a push's jobs ran past its timeout (tests.yml ar-5643;
# queue doc, ledger and gate guard ar-8798). The list's home is tests.yml's &text-only; a copy in
# another workflow (a YAML anchor cannot cross files) must keep every line, or a new binary type
# stays in one fetch.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows"
}

# excludes FILE -> the sparse-checkout exclusion lines (`!*.ext`) in FILE, unindented, one per line.
excludes() {
  sed -nE 's/^ +(!\*\.[A-Za-z0-9]+)$/\1/p' "$1"
}

# anchor_lines FILE ANCHOR -> the lines of the step whose `with:` defines &ANCHOR, from that line to the
# next step, so tests.yml's two lists (&text-only, &rust-checkout) are read apart.
anchor_lines() {
  sed -n "/^ \{8\}with: &$2\$/,/^      - /p" "$1"
}

@test "every workflow's text-only exclusions equal tests.yml's &text-only list" {
  local home f n=0
  home=$(excludes <(anchor_lines "$WF/tests.yml" text-only))
  [ -n "$home" ] || fail "tests.yml has no !*.ext lines: its &text-only list moved or changed form"
  for f in "$WF"/*.yml; do
    [ "$f" != "$WF/tests.yml" ] || continue
    [ -n "$(excludes "$f")" ] || continue
    n=$((n + 1))
    # The list works only with these two: without blob:none the binaries are fetched anyway, and in
    # cone mode the ! lines are not exclusions.
    grep -qE '^ +filter: blob:none$' "$f" || fail "$(basename "$f") has the text-only list but no filter: blob:none"
    grep -qE '^ +sparse-checkout-cone-mode: false$' "$f" || fail "$(basename "$f") has the text-only list but not sparse-checkout-cone-mode: false"
    assert_equal "$(basename "$f"): $(excludes "$f" | tr '\n' ' ')" "$(basename "$f"): $(tr '\n' ' ' <<<"$home")"
  done
  ((n >= 3)) || fail "found $n workflows with a text-only copy, expected queue-doc, ledger and gate-guard at least"
}

@test "excludes reads indented !*.ext lines and nothing else" {
  printf '          sparse-checkout: |\n            /*\n            !*.ttf\n            !*.png\n      - run: echo "!*.x"\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run excludes "$BATS_TEST_TMPDIR/wf.yml"
  assert_output $'!*.ttf\n!*.png'
}

# checkouts FILE -> one line per text-only checkout step in FILE, in order: "first" for an actions/checkout
# step with id: checkout, timeout-minutes and continue-on-error: true, "retry" for an actions/checkout step
# with the `if:` that follows a first; anything else is "bare" (uncapped) or "orphan" (a retry with no first
# before it). A first still open at the end of the file prints "unpaired". Step keys sit at 8 spaces, so a
# job-level timeout-minutes (4) is never read as a step's.
checkouts() {
  awk '
    function flush() { if (open) print "unpaired"; open = 0 }
    /^      - / { id = 0; to = 0; coe = 0; cond = 0; co = 0 }
    /^      - id: checkout$/ { id = 1 }
    /^( {6}- | {8})uses: actions\/checkout@/ { co = 1 }
    /^ {8}timeout-minutes: [0-9]+$/ { to = 1 }
    /^ {8}continue-on-error: true$/ { coe = 1 }
    /^ {8}if: steps\.checkout\.outcome != .success.$/ { cond = 1 }
    /^ {8}with: [&*](text-only|rust-checkout)$/ {
      if (!co) print "bare"
      else if (id && to && coe) { if (open) print "unpaired"; print "first"; open = 1 }
      else if (cond && to) { if (open) { print "retry"; open = 0 } else print "orphan" }
      else print "bare"
    }
    END { flush() }
  ' "$1"
}

@test "every text-only checkout in tests.yml is capped and retried once (ar-9857)" {
  # A checkout stalled 10 minutes in run 49654230471 until the job cap cancelled it: each attempt is
  # capped, and a second one runs only when the first failed.
  run checkouts "$WF/tests.yml"
  assert_success
  refute_output --partial bare
  refute_output --partial orphan
  refute_output --partial unpaired
  assert_equal "$(grep -c '^first$' <<<"$output")" "$(grep -c '^retry$' <<<"$output")"
  ((${#lines[@]} >= 8)) || fail "found ${#lines[@]} text-only checkouts, expected the weights, picks, fast-shard and rust pairs"
}

@test "the rust job's checkout is a capped, retried pair whose list is &text-only's plus .local/src (ar-10597)" {
  # Three full rust checkouts took 325 to 817 s at once on 2026-12-19, and one ran into the job's 20 min cap.
  local rust list
  rust=$(sed -n '/^  rust:$/,/^  [a-z][a-z-]*:$/p' "$WF/tests.yml")
  [ -n "$rust" ] || fail "tests.yml has no rust job"
  run checkouts <(printf '%s\n' "$rust")
  assert_output $'first\nretry'
  [ "$(grep -c 'uses: actions/checkout@' <<<"$rust")" -eq 2 ] || fail "the rust job has a checkout outside its capped pair"
  list=$(anchor_lines "$WF/tests.yml" rust-checkout)
  grep -qE '^ +filter: blob:none$' <<<"$list" || fail "&rust-checkout has no filter: blob:none, so it fetches every binary"
  grep -qE '^ +sparse-checkout-cone-mode: false$' <<<"$list" || fail "&rust-checkout is in cone mode, where the ! lines are not exclusions"
  assert_equal "$(excludes <(printf '%s\n' "$list") | tr '\n' ' ')" "$(excludes <(anchor_lines "$WF/tests.yml" text-only) | tr '\n' ' ')"
  # Last, so it wins over the exclusions: agent-web's include_bytes! reads web-kit's woff2 fonts.
  assert_equal "$(grep -E '^ +[/!]' <<<"$list" | tail -1 | sed 's/^ *//')" '/.local/src/**'
}

@test "the image job's checkout is a capped, retried text-only pair (ar-10713)" {
  # Its full checkout took 933 to 1496 s on 8 pods while the home WAN was saturated (2026-12-19 01:00-01:50Z)
  # and ran to the job's 25 minute guard. The image tag hashes text only, so the binaries add nothing.
  local img
  img=$(sed -n '/^  image:$/,/^  [a-z][a-z-]*:$/p' "$WF/tests.yml")
  [ -n "$img" ] || fail "tests.yml has no image job"
  run checkouts <(printf '%s\n' "$img")
  assert_output $'first\nretry'
  [ "$(grep -c 'uses: actions/checkout@' <<<"$img")" -eq 2 ] || fail "the image job has a checkout outside its capped pair"
  [ "$(grep -c 'with: \*text-only$' <<<"$img")" -eq 2 ] || fail "the image job's pair is not both &text-only"
  # The tag hashes tests/docker.sh's CONTEXT, so that directory must hold no file the list excludes.
  ! grep -qE '\.(ttf|jpe?g|png|woff2|webp|wav|pb)$' <<<"$(git -C "$BATS_TEST_DIRNAME/../.." ls-files .local/src/tmux/patched)" || fail "a binary type sits in the image's build context, which the text-only checkout drops"
}

@test "queue-bin-save's checkout is a capped, retried text-only pair (ar-11145)" {
  # The merge queue waits for this pool job, so one slow full checkout there would drop a good PR.
  local save
  save=$(sed -n '/^  queue-bin-save:$/,/^  [a-z][a-z-]*:$/p' "$WF/tests.yml")
  [ -n "$save" ] || fail "tests.yml has no queue-bin-save job"
  run checkouts <(printf '%s\n' "$save")
  assert_output $'first\nretry'
  [ "$(grep -c 'uses: actions/checkout@' <<<"$save")" -eq 2 ] || fail "queue-bin-save has a checkout outside its capped pair"
}

@test "anchor_lines reads one anchored step and not the next" {
  printf '      - id: a\n        with: &one\n          x: |\n            !*.png\n      - id: b\n        with: &two\n            !*.wav\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run excludes <(anchor_lines "$BATS_TEST_TMPDIR/wf.yml" one)
  assert_output '!*.png'
}

# workflow_env FILE NAME -> the value of NAME in FILE's top-level env: block (2-space keys under a
# column-0 `env:`), empty when it is not there. A job's or step's env sits deeper and is never read.
workflow_env() {
  awk -v k="$2" '
    /^[^ #]/ { top = ($0 == "env:") }
    top && $1 == k ":" { print $2; exit }
  ' "$1"
}

@test "every blob:none workflow aborts a silent git transfer inside the checkout guard (ar-10545)" {
  # A dead connection left git silent until the 2 minute guard, twice in job 155470830651, and the
  # action's fetch retry never ran. The action fetches up to 3 times with waits of up to 20 s, so
  # three silent attempts must end inside tests.yml's shortest checkout guard.
  local f limit time guard n=0
  guard=$(sed -nE '/^      - id: checkout$/,/^      - /s/^ {8}timeout-minutes: ([0-9]+)$/\1/p' "$WF/tests.yml" | sort -n | awk 'NR<=1')
  [ -n "$guard" ] || fail "tests.yml has no id: checkout step with a timeout-minutes: the guard moved"
  for f in "$WF"/*.yml; do
    grep -qE '^ +filter: blob:none$' "$f" || continue
    n=$((n + 1))
    limit=$(workflow_env "$f" GIT_HTTP_LOW_SPEED_LIMIT)
    time=$(workflow_env "$f" GIT_HTTP_LOW_SPEED_TIME)
    [[ "$limit" =~ ^[1-9][0-9]*$ ]] || fail "$(basename "$f"): workflow env has no GIT_HTTP_LOW_SPEED_LIMIT (got '$limit')"
    [[ "$time" =~ ^[1-9][0-9]*$ ]] || fail "$(basename "$f"): workflow env has no GIT_HTTP_LOW_SPEED_TIME (got '$time')"
    ((3 * time + 2 * 20 < guard * 60)) || fail "$(basename "$f"): GIT_HTTP_LOW_SPEED_TIME=$time lets three dead fetches overrun the ${guard} minute guard"
    ((time >= 10)) || fail "$(basename "$f"): GIT_HTTP_LOW_SPEED_TIME=$time would trip on a live transfer (healthy fetch phase: 4 s max)"
  done
  ((n >= 5)) || fail "found $n blob:none workflows, expected tests, queue-doc, ledger, gate-guard and skill-lint"
}

@test "workflow_env reads the top-level env only" {
  printf 'env:\n  A: 1\n  # B: 9\njobs:\n  x:\n    env:\n      B: 2\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run workflow_env "$BATS_TEST_TMPDIR/wf.yml" A
  assert_output 1
  run workflow_env "$BATS_TEST_TMPDIR/wf.yml" B
  assert_output ''
}

@test "checkouts flags an uncapped text-only checkout as bare" {
  printf '      - uses: actions/checkout@v4\n        with: *text-only\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run checkouts "$BATS_TEST_TMPDIR/wf.yml"
  assert_output bare
}

@test "checkouts flags a retry that is not a checkout, and one with no first before it" {
  printf '      - id: checkout\n        uses: actions/checkout@v4\n        timeout-minutes: 2\n        continue-on-error: true\n        with: *text-only\n      - run: echo hi\n        if: steps.checkout.outcome != '"'"'success'"'"'\n        timeout-minutes: 2\n        with: *text-only\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run checkouts "$BATS_TEST_TMPDIR/wf.yml"
  assert_output $'first\nbare\nunpaired'
  printf '      - name: x\n        if: steps.checkout.outcome != '"'"'success'"'"'\n        uses: actions/checkout@v4\n        timeout-minutes: 2\n        with: *text-only\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run checkouts "$BATS_TEST_TMPDIR/wf.yml"
  assert_output orphan
}

# jobpod_checkouts FILE -> "capped JOB" or "uncapped JOB" for each actions/checkout step in a job whose
# runs-on is &job-pod or *job-pod, capped when the step has its own timeout-minutes (8 spaces, never the job's).
jobpod_checkouts() {
  awk '
    function end_step() { if (co) print (to ? "capped " : "uncapped ") job; co = 0; to = 0 }
    /^  [A-Za-z0-9_-]+:/ { end_step(); job = $1; sub(/:$/, "", job); pod = 0; next }
    /^    runs-on: [&*]job-pod( |$)/ { pod = 1 }
    /^      - / { end_step() }
    pod && /^( {6}- | {8})uses: actions\/checkout@/ { co = 1 }
    pod && /^ {8}timeout-minutes: [0-9]+$/ { to = 1 }
    END { end_step() }
  ' "$1"
}

@test "every checkout on a job-pod job in tests.yml has its own step guard (ar-10235)" {
  # queue-bin's checkout, on a job pod then, printed nothing for 10 minutes until the job cap cancelled it (run 49605918967):
  # a step guard fails it at the checkout step in 2 minutes instead.
  run jobpod_checkouts "$WF/tests.yml"
  assert_success
  refute_output --partial uncapped
  ((${#lines[@]} >= 8)) || fail "found ${#lines[@]} job-pod checkouts, expected fast's pair and queue-bin-base, notes-bin, notes, lint, ui and fail-before"
}

@test "jobpod_checkouts flags an uncapped checkout on a job-pod job and skips other runners" {
  printf '  a:\n    runs-on: *job-pod\n    timeout-minutes: 10\n    steps:\n      - uses: actions/checkout@v4\n      - run: echo\n        timeout-minutes: 1\n  b:\n    runs-on: *pool\n    steps:\n      - uses: actions/checkout@v4\n  c:\n    runs-on: *job-pod\n    steps:\n      - uses: actions/checkout@v4\n        timeout-minutes: 2\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run jobpod_checkouts "$BATS_TEST_TMPDIR/wf.yml"
  assert_output $'uncapped a\ncapped c'
}
