#!/usr/bin/env bats
# block-poll.py: PreToolUse deny for the poll shapes that spend turns on waiting. Every allow
# case is the negative control for the deny case above it: same loop, one thing different.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/block-poll.py"
}

fg() { jq -nc --arg c "$1" '{tool_name:"Bash", tool_input:{command:$c}}' | python3 "$GUARD"; }
bg() { jq -nc --arg c "$1" '{tool_name:"Bash", tool_input:{command:$c, run_in_background:true}}' | python3 "$GUARD"; }

# the reason leads with the hook's name: session-outcomes counts a denial by it (guards)
denied() { assert_success; assert_output --partial '"permissionDecision": "deny"'; assert_output --partial '"permissionDecisionReason": "block-poll: '; }
allowed() { assert_success; assert_output ""; }

@test "gh run watch is no longer this hook's: hand_methods.bats owns that deny" {
  run fg 'gh run watch 123456 --exit-status'
  allowed
}

@test "the overnight timeout-bash-until form is denied in the foreground" {
  run fg 'timeout 590 bash -c "until grep -q landed /tmp/x/tasks/b1.output; do sleep 20; done"; tail -n 5 /tmp/x/tasks/b1.output'
  denied
  assert_output --partial 'run_in_background'
  assert_output --partial 'gh-run-wait <run-id>'
}

@test "the same wait with run_in_background is allowed" {
  run bg 'timeout 590 bash -c "until grep -q landed /tmp/x/tasks/b1.output; do sleep 20; done"'
  allowed
}

@test "plain until, while-true and while-not loops that sleep are denied" {
  run fg 'until gh pr view 12 --json state -q .state | grep -q MERGED; do sleep 30; done'
  denied
  run fg 'while true; do gh pr checks 12 && break; sleep 15; done'
  denied
  run fg $'while ! test -f out.txt\ndo\n  sleep 5\ndone'
  denied
  run bash -c "jq -nc --arg c \"until x; do sleep 1; done\" '{tool_name:\"Bash\", tool_input:{command:\$c}}' | python3 '$GUARD'"
  denied
}

@test "a bash -lc payload is checked as code" {
  run fg "bash -lc 'until test -f done.flag; do sleep 2; done'"
  denied
}

@test "a for loop that sleeps and breaks out is a poll; one that only paces is not" {
  run fg 'for i in $(seq 60); do gh pr checks 12 >/dev/null && break; sleep 20; done'
  denied
  run fg 'for f in a b c; do curl -s "https://x/$f"; sleep 1; done'
  allowed
}

@test "a bounded sample, a counted for whose sleeps total at most 600 s, is allowed (ar-11898)" {
  run fg 'for i in $(seq 1 12); do r=$(gh run list --json databaseId); [ -n "$r" ] && break; sleep 10; done'
  allowed
  run fg $'# Forgejo sends no event: one bounded sample loop\nCADENCE=20; for i in $(seq 1 26); do s=$(curl -s x); [ "$s" = ok ] && break; sleep $CADENCE; done'
  allowed
  run fg 'w=60; for i in 1 2 3 4; do sleep ${w}; gh run view 5 && break; done'
  allowed
  run fg 'for n in {1..55}; do curl -sf x && break; sleep 10; done'
  allowed
  run fg 'for ((i=0; i<30; i++)); do curl -sf localhost:8080/health && break; sleep 0.5; done'
  allowed
  run fg 'for i in 1 2 3; do x && break; sleep 1m; done'
  allowed
}

@test "a for poll past 600 s, or whose count or sleep the command does not fix, is still denied" {
  run fg 'for i in {1..100}; do x && break; sleep 10; done'
  denied
  run fg 'for i in $(seq $N); do x && break; sleep 5; done'
  denied
  run fg 'for i in 1 2 3; do x && break; sleep $W; done'
  denied
  run fg 'W=5; W=900; for i in 1 2; do x && break; sleep $W; done'
  denied
  run fg 'for ((;;)); do x && break; sleep 1; done'
  denied
  run fg 'for f in *; do x && break; sleep 1; done'
  denied
  # A nested loop multiplies the count, and a sleep that changes per pass is not one length.
  run fg 'for i in $(seq 1 30); do for j in $(seq 1 30); do x && break; sleep 10; done; done'
  denied
  run fg 'for ((i=0; i<30; i--)); do x && break; sleep 1; done'
  denied
  run fg 'for ((i=0; i<30; )); do x && break; sleep 1; done'
  denied
  run fg 'W=1; for i in 1 2 3; do x && break; sleep $W; ((W*=100)); done'
  denied
  run fg 'W=1; for i in 1 2 3; do x && break; sleep $W; W+=0; done'
  denied
}

# The Monitor tool reaches the hook as a Bash call that carries Monitor's own timeout_ms.
mon() { jq -nc --arg c "$1" '{tool_name:"Bash", tool_input:{command:$c, description:"d", timeout_ms:300000}}' | python3 "$GUARD"; }

@test "a Monitor wait, as the live hook sees it, is allowed; its pgrep -f wait is still denied (ar-11898)" {
  run mon 'until id=$(gh run list --json databaseId --jq ".[0].databaseId") && [ -n "$id" ]; do sleep 30; done; echo "run $id"'
  allowed
  run mon "tail -f $BATS_TEST_TMPDIR/tasks/b1.output | grep --line-buffered done"
  allowed
  run mon 'while pgrep -f "agent-land 7193" >/dev/null; do sleep 15; done'
  denied
  run fg 'until id=$(gh run list --json databaseId --jq ".[0].databaseId") && [ -n "$id" ]; do sleep 30; done'
  denied
}

@test "loops that do not sleep, and while-read with a sleep, are allowed" {
  run fg 'git ls-files | while read -r f; do wc -l "$f"; done'
  allowed
  run fg 'until [ $n -ge 3 ]; do n=$((n+1)); done'
  allowed
  run fg 'cat urls | while read u; do curl -s "$u"; sleep 1; done'
  allowed
}

@test "a sleep after the loop is not a sleep inside it" {
  run fg 'for f in *.md; do echo "$f"; done; sleep 2'
  allowed
}

@test "a script file that loops is allowed" {
  run fg 'bash scripts/test/run.sh --filter Foo.Bar'
  allowed
}

@test "loop words in quoted text and in a heredoc body are not code" {
  run fg 'git commit -m "deny until/while loops that do sleep, and gh run watch; done"'
  allowed
  run fg $'cat > poll.sh <<\'EOF\'\nuntil test -f x; do sleep 5; done\nEOF\nchmod +x poll.sh'
  allowed
}

@test "a loop after a heredoc is still checked" {
  run fg $'cat > a.txt <<EOF\nhi\nEOF\nuntil test -f x; do sleep 5; done'
  denied
}

@test "a second loop is checked when the first is innocent" {
  run fg 'for f in a b; do echo $f; done; until test -f x; do sleep 5; done'
  denied
}

@test "other tools and bad input fail open" {
  run bash -c "echo '{\"tool_name\":\"Read\",\"tool_input\":{\"file_path\":\"/x\"}}' | python3 '$GUARD'"
  allowed
  run bash -c "echo '{\"tool_name\":\"Grep\",\"tool_input\":{\"pattern\":\"tasks/x.output\"}}' | python3 '$GUARD'"
  allowed
  run bash -c "echo 'not json' | python3 '$GUARD'"
  allowed
}

@test "the settings.json command fails open when the hook file is missing" {
  # python3 exits 2 on a missing script, and exit 2 from a PreToolUse hook blocks every Bash call.
  cmd=$(jq -r '.hooks.PreToolUse[].hooks[].command | select(test("block-poll"))' "$BATS_TEST_DIRNAME/../../.claude/fleet/settings.json")
  [ -n "$cmd" ]
  run env HOME="$BATS_TEST_TMPDIR" bash -c "echo '{}' | $cmd"
  assert_success
}

# A live background run holds its tasks/<id>.output open; the guard scans /proc for that holder (lsof where there is no /proc).
# The id is unique to the test, since the fast tiers run tests in parallel and every process is scanned.
live_task() {
  TASK_ID="bp${$}x${BATS_TEST_NUMBER}x${RANDOM}"
  OUT="$BATS_TEST_TMPDIR/sess/tasks/$TASK_ID.output"
  mkdir -p "${OUT%/*}"
  sleep 60 > "$OUT" &
  HOLDER=$!
}

@test "reading a live background task's output in the foreground is denied" {
  live_task
  run fg "tail -n 20 $OUT"
  kill "$HOLDER"
  denied
  assert_output --partial "$TASK_ID is still running"
  assert_output --partial 'Monitor'
}

@test "the same read is allowed once the run exits, and in the background while it runs" {
  live_task
  run bg "until grep -q done $OUT; do sleep 5; done"
  allowed
  kill "$HOLDER"; wait "$HOLDER" 2>/dev/null || true
  run fg "tail -n 20 $OUT"
  allowed
  run fg "cat $BATS_TEST_TMPDIR/sess/tasks/nobody${RANDOM}.output"
  allowed
}

rd() { jq -nc --arg f "$1" '{tool_name:"Read", tool_input:{file_path:$f}}' | python3 "$GUARD"; }

@test "the Read tool on a live task's output is denied; after the run exits it is allowed" {
  live_task
  run rd "$OUT"
  denied
  assert_output --partial "$TASK_ID is still running"
  kill "$HOLDER"; wait "$HOLDER" 2>/dev/null || true
  run rd "$OUT"
  allowed
}

@test "settings.json runs block-poll on Read; on Bash walker-guards runs it, with the same deny" {
  run jq -r '.hooks.PreToolUse[] | select(.hooks[].command | test("block-poll")) | .matcher' "$BATS_TEST_DIRNAME/../../.claude/fleet/settings.json"
  assert_output 'Read'
  W="${GUARD%/*}/walker-guards.py"
  GUARD=$W run fg 'until false; do sleep 5; done'
  denied
  GUARD=$W run bg 'until false; do sleep 5; done'
  allowed
}

@test "negative control: a Monitor until-loop, the sanctioned wait, is allowed" {
  run bash -c "jq -nc '{tool_name:\"Monitor\", tool_input:{command:\"until grep -q done out.log; do sleep 5; done\"}}' | python3 '$GUARD'"
  allowed
}

@test "a heredoc marker inside quoted text hides nothing after it" {
  run fg $'git commit -m "doc <<EOF syntax"\nuntil gh pr view 1; do sleep 5; done'
  denied
  run fg $'cat <<EOF\nuntil x; do sleep 5; done\nEOF'
  allowed
}

# Each body holds an apostrophe or a loop: read as code, the one hid every command after it from the
# Bash guards, and the other was refused as a wait.
@test "a heredoc ends where bash ends it, whatever its word looks like" {
  local doc word="don't" loop='until x; do sleep 5; done'
  for doc in $'cat <<\\EOF\nBODY\nEOF' $'cat <<\'END-DOC\'\nBODY\nEND-DOC' $'cat <<\'END DOC\' >f\nBODY\nEND DOC' $'cat <<E.F\nBODY\nE.F' \
    $'cat <<EOF\n EOF\nBODY\nEOF' $'cat <<-EOF\nBODY\n\t\tEOF' $'cat <<A <<B\nx\nA\nBODY\nB'; do
    run fg "${doc/BODY/"$word"}"$'\n'"$loop"
    denied || { echo "hides the loop after it: $doc" >&2; return 1; }
    run fg "${doc/BODY/"$loop"}"
    allowed || { echo "reads its body as code: $doc" >&2; return 1; }
  done
}

@test "a << that no line ends opens no heredoc" {
  run fg $'echo $((1<<N))\nuntil gh pr view 1; do sleep 5; done'
  denied
}

# ar-5878: a pgrep -f wait matches its own shell and other sessions' processes, so it never ends.
@test "a pgrep -f wait loop is denied in the background too, in any wrapper" {
  run bg 'while pgrep -f suite.sh >/dev/null; do sleep 30; done'
  denied
  assert_output --partial 'tail --pid'
  run bg "ssh host 'until ! pgrep -af ansible-playbook; do sleep 20; done'"
  denied
  run bg 'bash -c "while true; do pgrep -f build.sh || break; sleep 5; done"'
  denied
  run bg 'while pgrep --full make; do sleep 1; done'
  denied
  run fg 'while pgrep -f x; do sleep 1; done'
  assert_output --partial 'pgrep -f'
}

@test "the hc-1696 form, a heredoc fed to ssh bash -s, is denied; the same body written to a file is not run" {
  run bg $'ssh host \'bash -s\' <<\'EOF\' >/dev/null 2>&1\ncd /tmp\nfor p in a b; do kubectl logs $p > r-$p.txt & done\nwhile pgrep -f "hc1696-probe" >/dev/null; do sleep 10; done\nEOF'
  denied
  assert_output --partial 'pgrep -f'
  run bg $'cat > w.sh <<\'EOF\'\nwhile pgrep -f x; do sleep 1; done\nEOF'
  allowed
}

@test "negative control: waits on a PID, an exact-name pgrep and a one-off pgrep -f are allowed" {
  run bg 'while kill -0 "$pid"; do sleep 5; done'
  allowed
  run bg 'while pgrep -x make >/dev/null; do sleep 5; done'
  allowed
  run bg 'while pgrep -F run.pid >/dev/null; do sleep 5; done'
  allowed
  run fg 'pgrep -fa claude | head -3'
  allowed
  run fg 'tail --pid=1234 -f /dev/null'
  allowed
  run fg 'git commit -m "while pgrep -f x; do sleep 1; done"'
  allowed
}

@test "code review cases: a quoted substitution and a shell after the marker are denied; a one-off kill loop and a file write are not" {
  run bg 'while [ -n "$(pgrep -f x)" ]; do sleep 1; done'
  denied
  run bg $'cat <<EOF | ssh host bash -s\nwhile pgrep -f probe; do sleep 5; done\nEOF'
  denied
  run bg $'/bin/bash <<EOF\nwhile pgrep -f probe; do sleep 5; done\nEOF'
  denied
  run fg 'for p in $(pgrep -f chrome); do kill $p; done'
  allowed
  run bg 'while pgrep -fx "make all"; do sleep 1; done'
  allowed
  run bg $'ssh host \'cat > /tmp/w.sh\' <<EOF\nwhile pgrep -f probe; do sleep 5; done\nEOF'
  allowed
}
