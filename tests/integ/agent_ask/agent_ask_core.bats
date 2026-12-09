#!/usr/bin/env bats
# agent-ask lib/store.sh, queue.sh, session.sh and the helpers view.sh, answer.sh and due.sh hold: the ask-store helpers the verbs share: option naming, field drops, load_ask, ages and wrapping, the queue holds, the human-cancel floor, parking and session lookups.
# Each case sources the lib (and the .local/lib files it reads) into the test; HOME is sandboxed. The setup and helpers are in common.bash beside it.
# shard-seconds: 6 (an estimate, never measured)

load 'common'

# core: the lib in this shell over the sandboxed store, as the entry sources it.
core() {
  local l="$REPO_ROOT/.local/lib"
  # shellcheck source=/dev/null
  . "$l/fmt.sh"; . "$l/frontmatter.sh"; . "$l/ask-store.sh"; . "$l/claude-transcript.sh"
  # The store helpers call the Rust front by $ASK_BIN, as the entry sets it: the sandbox's bin.
  ASK_BIN="$SANDBOX/bin"
  local lib
  for lib in store queue session view answer due; do
    # shellcheck source=/dev/null
    . "$REPO_ROOT/.local/src/agent-ask/lib/$lib.sh"
  done
  ASKS_ROOT="$(ask_root)"
  mkdir -p "$ASKS_ROOT/demo"
}

# nope <cmd>...: fails the test when <cmd> succeeds, in this shell (a bare `! cmd` never fails a bats test).
nope() { if "$@"; then echo "succeeded: $*" >&2; return 1; fi; }

# holds_stub <rc> [tsv]: AGENT_ASK_QUEUE_CMD answers ask-holds and human-work with <tsv>, exiting <rc>.
# Outside the sandbox dir: agent-ask runs the command unquoted and the sandbox path has a space.
holds_stub() {
  printf '%s' "${2:-}" >"$BATS_TEST_TMPDIR/holds.tsv"
  cat >"$BATS_TEST_TMPDIR/aq-holds" <<STUB
#!/usr/bin/env bash
printf '%s\n' "\$*" >>"$BATS_TEST_TMPDIR/aq.log"
cat "$BATS_TEST_TMPDIR/holds.tsv"
exit $1
STUB
  chmod +x "$BATS_TEST_TMPDIR/aq-holds"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq-holds"
  unset QUEUE_ASKS QUEUE_HOLDS QUEUE_READ
}

@test "core named_options: an exact option alone; whole words; a longer option hides the one inside it; a one-letter option only as a token" {
  core
  run named_options 'approve|approve-with-edits|reject' 'approve-with-edits, fix the title'
  assert_output 'approve-with-edits'
  run named_options 'yes|no' 'YES'
  assert_output 'yes'
  run named_options 'go|stop' 'ago we said stop'
  assert_output 'stop'
  run named_options 'go|stop' 'go, then stop'
  assert_output $'go\nstop'
  # One letter: a token followed by punctuation, the end or a list word, never by a word (ar-65).
  run named_options 'a|b|c' 'a new problem found'
  assert_output ''
  for t in 'b' 'b: the second' 'go with b' 'b (keeps the cache)' 'b, please'; do
    run named_options 'a|b|c' "$t"
    assert_output 'b'
  done
  run named_options 'a|b|c' 'a or b'
  assert_output $'a\nb'
  # An option that is a glob is read literally, never matched against the cwd.
  run named_options '*|keep' '*'
  assert_output '*'
  # named_option: the one named option, else nothing and a failure.
  run named_option 'a|b|c' 'go with b'
  assert_success; assert_output 'b'
  run named_option 'a|b|c' 'a or b'
  assert_failure; assert_output ''
  run named_option 'a|b|c' 'none of these'
  assert_failure; assert_output ''
}

@test "core word_in: a whole-word occurrence anywhere, as grep -wF reads it" {
  core
  word_in go 'go'
  word_in go "let's go."
  word_in go 'ago, then go'
  word_in go-on 'x go-on y'
  nope word_in go 'ago'
  nope word_in go 'go_on'
  nope word_in go 'goal 2go'
  nope word_in '' 'anything'
}

@test "core drop_field: drops those keys' lines in place, keeps every other line and leaves no temp file; drop_arm drops the arm and any extra key" {
  core
  f="$ASKS_ROOT/demo/A1.md"
  printf '%s\n' 'id: A1' 'status: pending' 'assume_at: 2026-12-05T10:00:00Z' 'assume_answer: yes' \
    'verdict: hold' 'note: keeps assume_at: inside a value' 'assume_at:no-space' > "$f"
  drop_field "$f" verdict
  assert_equal "$(cat "$f")" "$(printf '%s\n' 'id: A1' 'status: pending' 'assume_at: 2026-12-05T10:00:00Z' 'assume_answer: yes' 'note: keeps assume_at: inside a value' 'assume_at:no-space')"
  drop_arm "$f" status
  assert_equal "$(cat "$f")" "$(printf '%s\n' 'id: A1' 'note: keeps assume_at: inside a value' 'assume_at:no-space')"
  run compgen -G "$f.*"
  assert_failure
}

@test "core load_ask: the first value of each key, whole past its first ': ', and no line without one" {
  core
  f="$ASKS_ROOT/demo/A2.md"
  printf '%s\n' 'id: A2' 'question: pick one: a or b' 'options: a|b' 'options: later' 'a body line' ': no key' 'resume: x' > "$f"
  printf 'last: no newline' >> "$f"
  declare -A ASK
  load_ask "$f"
  assert_equal "${ASK[id]}" A2
  assert_equal "${ASK[question]}" 'pick one: a or b'
  assert_equal "${ASK[options]}" 'a|b'
  assert_equal "${ASK[last]}" 'no newline'
  assert_equal "${#ASK[@]}" 5
}

@test "core age_of and wrap: minutes under an hour, hours under two days, then days; unparseable is empty; wrap indents every line to the card width" {
  core
  assert_equal "$(age_of "$(date -d '-5 minutes' +%FT%T%z)")" 5m
  assert_equal "$(age_of "$(date -d '-90 minutes' +%FT%T%z)")" 1h
  assert_equal "$(age_of "$(date -d '-47 hours' +%FT%T%z)")" 47h
  assert_equal "$(age_of "$(date -d '-80 hours' +%FT%T%z)")" 3d
  assert_equal "$(age_of "$(date -d '+2 hours' +%FT%T%z)")" 0m
  run age_of 'not a date'
  assert_success; assert_output ''
  CARD_WIDTH=24 run wrap '  ' 'one two three four five six seven eight'
  assert_success
  for l in "${lines[@]}"; do
    [[ "$l" == '  '[!\ ]* && "${#l}" -le 24 && "$l" != *' ' ]] || { echo "bad line: '$l'" >&2; return 1; }
  done
  read -ra words <<<"${lines[*]}"
  assert_equal "${words[*]}" 'one two three four five six seven eight'
  # A width under 20 wraps at 20, never narrower.
  CARD_WIDTH=5 run wrap '' 'aaaa bbbb cccc dddd eeee ffff'
  assert_line --index 0 'aaaa bbbb cccc dddd'
}

@test "core queue_waits and queue_holders: from one ask-holds read, by whole id; an unreadable queue holds nothing and says so in QUEUE_READ" {
  core
  holds_stub 0 $'fix-menu\tK1\tyes|go\nship\tK1\t\nother\tK12\tok\n'
  queue_waits K1
  nope queue_waits K
  nope queue_waits fix-menu
  assert_equal "$QUEUE_READ" 1
  assert_equal "$(queue_holders K1)" $'fix-menu\tyes|go\nship\t'
  assert_equal "$(queue_holders K12)" $'other\tok'
  # One read a run: the second call reads the cache.
  assert_equal "$(grep -c ask-holds "$BATS_TEST_TMPDIR/aq.log")" 1
  holds_stub 1 ''
  nope queue_waits K1
  assert_equal "$QUEUE_READ" ''
}

@test "core human_cancel: the human's items the answer could drop, comma-joined; an unreadable queue holds an ask that runs agent-queue or offers cancel or drop" {
  core
  f="$ASKS_ROOT/demo/H1.md"
  printf '%s\n' 'id: H1' 'options: keep|go' > "$f"
  holds_stub 0 $'hc-820\nhc-821\n'
  run human_cancel "$f"
  assert_success; assert_output 'hc-820, hc-821'
  assert_equal "$(tail -1 "$BATS_TEST_TMPDIR/aq.log")" 'human-work H1'
  # Given the answer, the queue is asked about that answer.
  run human_cancel "$f" keep
  assert_equal "$(tail -1 "$BATS_TEST_TMPDIR/aq.log")" 'human-work H1 --answer keep'
  holds_stub 0 ''
  run human_cancel "$f"
  assert_failure; assert_output ''
  # The queue cannot be read: the ask's own lines decide, failing toward the human.
  holds_stub 1 ''
  run human_cancel "$f"
  assert_failure; assert_output ''
  for line in 'resume: agent-queue cancel hc-820' 'options: cancel|keep' 'options: keep|drop' 'options: a|drop|b'; do
    printf '%s\n' 'id: H1' "$line" > "$f"
    run human_cancel "$f"
    assert_success; assert_output 'an item on a queue agent-ask could not read'
  done
  printf '%s\n' 'id: H1' 'options: dropped|keep' 'note: agent-queue cancel' > "$f"
  run human_cancel "$f"
  assert_failure
}

@test "core is_parked, in_dialog and ask_files: a parked_until still ahead; a waiting row; one project's asks or all of them" {
  core
  f="$ASKS_ROOT/demo/P1.md"
  printf '%s\n' 'id: P1' "parked_until: $(now_utc '+1 hour')" > "$f"
  is_parked "$f"
  printf '%s\n' 'id: P1' "parked_until: $(now_utc '-1 minute')" > "$f"
  nope is_parked "$f"
  printf '%s\n' 'id: P1' > "$f"
  nope is_parked "$f"
  in_dialog '{"status":"waiting"}'
  nope in_dialog '{"status":"idle"}'
  nope in_dialog ''
  mkdir -p "$ASKS_ROOT/other"
  : > "$ASKS_ROOT/other/O1.md"; : > "$ASKS_ROOT/other/O1.md.tmp"; : > "$ASKS_ROOT/demo/.lock"
  assert_equal "$(ask_files demo)" "$ASKS_ROOT/demo/P1.md"
  assert_equal "$(ask_files --all | sort)" "$(printf '%s\n' "$ASKS_ROOT/demo/P1.md" "$ASKS_ROOT/other/O1.md" | sort)"
  queue_changed
  [ -f "$ASKS_ROOT/.changed" ]
}

@test "core session_cwd and session_branch: the first cwd and the last top-level gitBranch of the transcript; nothing for an unknown session" {
  core
  t="$HOME/.claude/projects/-r-one/sess-1.jsonl"
  mkdir -p "${t%/*}"
  printf '%s\n' '{"type":"start"}' '{"cwd":"/r/one","gitBranch":"main"}' '{"cwd":"/r/two","gitBranch":"feat"}' \
    'not json "gitBranch": "torn"' '{"message":{"gitBranch":"quoted"}}' > "$t"
  assert_equal "$(session_cwd sess-1)" /r/one
  assert_equal "$(session_branch sess-1)" feat
  session_resumable sess-1
  run session_cwd nobody
  assert_success; assert_output ''
  run session_branch nobody
  assert_success; assert_output ''
  nope session_resumable nobody
}
