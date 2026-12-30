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
  ((${#lines[@]} >= 8)) || fail "found ${#lines[@]} text-only checkouts, expected the image, fast-shard, queue-bin-save and rust pairs"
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
  [ "$(grep -c 'with: [&*]text-only$' <<<"$img")" -eq 2 ] || fail "the image job's pair is not both &text-only"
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

# once_only FILE -> "JOB: fault" for each job whose checkout is not a capped pair: a first with id: checkout,
# a step timeout and continue-on-error, then one more capped actions/checkout with the same `with:`, run when the
# first did not succeed. A step that runs after a failure must also accept the second try, or it is skipped green.
# The gate job is left out: its checkout only draws results, and a failure there is reported, not fatal.
once_only() {
  python3 -I -c 'import sys, yaml
for name, job in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    cos = [s for s in job.get("steps", []) if str(s.get("uses", "")).startswith("actions/checkout@")]
    if name == "gate" or not cos:
        continue
    if any("timeout-minutes" not in s for s in cos):
        print(name + ": uncapped")
    first, again = cos[0], cos[1] if len(cos) == 2 else {}
    if not (first.get("id") == "checkout" and first.get("continue-on-error") is True and again.get("if") == "steps.checkout.outcome != \x27success\x27"
            and not again.get("continue-on-error") and first.get("with") == again.get("with")):
        print(name + ": no second try")
    for s in job["steps"]:
        cond = str(s.get("if", ""))
        if "steps.checkout.outcome == " in cond and "steps.%s.outcome == " % again.get("id") not in cond:
            print("%s: %s is skipped after a second try" % (name, s.get("name")))' "$1"
}

@test "every job in tests.yml checks out at most twice, each try capped (ar-10235, ar-1304)" {
  # Lint had one try; its checkout hung on a hosted runner and threw a queue build out (run 52424562781).
  run once_only "$WF/tests.yml"
  assert_success
  assert_output ''
}

@test "once_only names an uncapped checkout, a lone one, and a step the second try would skip" {
  cat > "$BATS_TEST_TMPDIR/wf.yml" <<'YML'
jobs:
  lone:
    steps:
      - uses: actions/checkout@v4
  gate:
    steps:
      - uses: actions/checkout@v4
  skips:
    steps:
      - {id: checkout, uses: actions/checkout@v4, timeout-minutes: 2, continue-on-error: true}
      - {id: checkout-again, if: "steps.checkout.outcome != 'success'", uses: actions/checkout@v4, timeout-minutes: 2}
      - {name: scan, if: "!cancelled() && steps.checkout.outcome == 'success'", run: scan}
YML
  run once_only "$BATS_TEST_TMPDIR/wf.yml"
  assert_output $'lone: uncapped\nlone: no second try\nskips: scan is skipped after a second try'
}

# said_script -> the run block of tests.yml's &checkout-said step, unindented, with its one expression
# filled in, so a test runs what a job runs.
said_script() {
  sed -n '/^      - &checkout-said$/,/^      - /p' "$WF/tests.yml" \
    | sed -n '/^ \{8\}run: |$/,/^ \{10\}exit 0$/p' | sed '1d; s/^ \{10\}//; s/\${{ steps.checkout.outcome }}/failure/'
}

@test "every retry checkout in tests.yml comes right after the one &checkout-said step (ar-10918)" {
  # A step's head is its `      - ` line; a retry is a step named "Check out again..." or an alias of one.
  run awk '
    /^      - / { prev = head; head = $0; said = (prev ~ /^      - [&*]checkout-said$/) }
    /^      - \*(full|base)-checkout-again$/ || /^( {6}- | {8})name: Check out again after a stalled checkout$/ {
      n++; if (!said) print "retry after: " prev
    }
    END { print n " retries" }
  ' "$WF/tests.yml"
  assert_success
  refute_output --partial 'retry after:'
  (( ${output% retries} >= 6 )) || fail "found $output"
}

@test "&checkout-said prints disk, inodes, DNS, node and .git on an arc- runner and exits 0 (ar-10918)" {
  local script
  script=$(said_script)
  [[ $script == *'exit 0' ]] || fail "could not read the &checkout-said run block"
  mkdir -p "$BATS_TEST_TMPDIR/ws/.git"
  RUNNER_NAME=arc-repo-dotfiles-pods-x GITHUB_WORKSPACE="$BATS_TEST_TMPDIR/ws" NODE_NAME= run bash -e -c "$script"
  assert_success
  assert_line --index 0 --partial '::warning::the first checkout ended failure'
  assert_output --partial 'node not set'
  assert_output --partial 'Inodes'
  assert_output --partial 'resolving github.com:'
  assert_output --regexp 'real'
  assert_output --partial "$BATS_TEST_TMPDIR/ws/.git"
}

@test "&checkout-said prints only the warning off ARC (ar-10918)" {
  RUNNER_NAME=GitHub-Actions-1 run bash -e -c "$(said_script)"
  assert_success
  assert_equal "${#lines[@]}" 1
}
