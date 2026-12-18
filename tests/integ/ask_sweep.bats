#!/usr/bin/env bats
# ask-sweep: a missed ask gets one row, and never twice.
# 2026-11-25: it no longer sweeps plans; reap files an orphan plan's phases (ar-5605).
# 2026-11-05: it read one repo, once a night; now every repo with a board and no client, per board.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SWEEP="$REPO_ROOT/.local/bin/ask-sweep"
  export ASK_SWEEP_DIR="$SANDBOX/state" ASK_SWEEP_TRANSCRIPTS="$SANDBOX/projects"
  export ASK_SWEEP_QUIET_MIN=0 ASK_SWEEP_CMD=model-stub AGENTCTL_STATE_DIR="$SANDBOX/agentctl"
  mkdir -p "$ASK_SWEEP_DIR" "$ASK_SWEEP_TRANSCRIPTS"
  # The registry: two personal repos with a board each, a client repo, and one with no board.
  R="$SANDBOX/repos"; mkdir -p "$R/board" "$R/two" "$R/work" "$R/loose"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  jq -n --arg r "$R" '{paths: {"\($r)/board": "board", "\($r)/two": "two", "\($r)/work": "work", "\($r)/loose": "loose"},
    trackers: {_comment: "x", board: {lab: "personal"}, two: {lab: "bnb"}, work: {lab: "client", client: "acme"}}}' > "$PROJECT_MAP_FILE"
  # Each repo's origin names its PR store key (o/<dir>); the store logs the keys it is asked for and answers none.
  for d in board two work loose; do git -C "$R/$d" init -q; git -C "$R/$d" remote add origin "https://github.com/o/$d.git"; done
  ss_script 'echo "$*" >> "$NOTES_FIXTURE/store.log"; case "$2" in o/two) echo "[{\"title\": \"fix(two): the merged one\", \"merged_at\": \"2999-01-01T00:00:00Z\"}, {\"title\": \"old, only touched\", \"merged_at\": \"2000-01-01T00:00:00Z\"}]" ;; *) echo "[]" ;; esac'
  gh_script 'echo "gh $*" >> "$NOTES_FIXTURE/gh.log"; exit 1'
  # The model saves each prompt and answers from model.out.<board>, else model.out
  stub model-stub 'for a; do case "$a" in *"## Messages"*) echo "the prompt came as an argument" >&2; exit 64 ;; esac; done; p="$(cat)"; b="$(sed -n "1s/^## Messages (\(.*\))$/\1/p" <<<"$p")"; echo "$b" >> "$NOTES_FIXTURE/model.log"; printf "%s" "$p" > "$NOTES_FIXTURE/prompt.$b"
    cat "$NOTES_FIXTURE/model.out.$b" 2>/dev/null || cat "$NOTES_FIXTURE/model.out" 2>/dev/null; exit "$(cat "$NOTES_FIXTURE/model.rc.$b" 2>/dev/null || cat "$NOTES_FIXTURE/model.rc" 2>/dev/null || echo 0)"'
  # The board: add files a row, refused as an open twin (exit 3) when that text is open already;
  # list prints the open rows.
  stub notes 'printf "notes %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; rows="$NOTES_FIXTURE/rows.$2"
    case "$5" in add) grep -qxF -- "${@: -1}" "$rows" 2>/dev/null && exit 3; echo "${@: -1}" >> "$rows" ;; list) cat "$rows" 2>/dev/null ;; esac; exit 0'
  # agent-queue is only logged: ask-sweep files no plan (ar-5605).
  stub agent-queue 'printf "agent-queue %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; exit 5'
}

# stub <name> <body>; a notes stub answers `notes row types` too, unless NO_ROW_TYPES is set.
stub() {
  local pre=''
  [ "$1" = notes ] && [ -z "${NO_ROW_TYPES:-}" ] && pre='[ "$1 $2" = "row types" ] && { echo "feat fix chore"; exit 0; }'
  printf '#!/usr/bin/env bash\n%s\n%s\n' "$pre" "$2" > "$SANDBOX/bin/$1"; chmod +x "$SANDBOX/bin/$1"
}

# message <text> [repo] [age]: a human message in a session run in that repo (default board), sent
# that long ago (default 3 hours); the transcript was last written an hour ago.
message() {
  local repo="${2:-board}" f
  f="$ASK_SWEEP_TRANSCRIPTS/x-$repo/s.jsonl"; mkdir -p "${f%/*}"
  jq -cn --arg t "$1" --arg c "$R/$repo" --arg ts "$(date -u -d "${3:-3 hours ago}" +%FT%T.000Z)" \
    '{type: "user", cwd: $c, timestamp: $ts, message: {content: $t}}' >> "$f"
  touch -d '1 hour ago' "$f"
}
TODAY="$(date -u -d '3 hours ago' +%m-%d)"
# answer <json line>...: what the model replies.
answer() { { echo ASK-SWEEP-START; printf '%s\n' "$@"; echo ASK-SWEEP-END; } > "$NOTES_FIXTURE/model.out"; }

@test "the summary says what it read, so a clean read never looks like no read" {
  message 'add a slide'
  message 'and a swing'
  answer
  run "$SWEEP" run
  assert_success
  assert_output --partial 'read 1 transcripts (0 unreadable, 2 new messages), asked 1 boards, filed 0'
  # the same run again: the transcript is read, its messages are past the watermark
  run "$SWEEP" run
  assert_success
  assert_output --partial 'read 1 transcripts (0 unreadable, 0 new messages), asked 0 boards'
}

@test "a missing transcripts dir is FAILED with why, not a clean zero" {
  rmdir "$ASK_SWEEP_TRANSCRIPTS"
  run "$SWEEP" run
  assert_failure
  assert_output --partial 'no transcripts dir'
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" FAILED
}

@test "a bad line hides no message after it, and a transcript with no cwd is counted unreadable" {
  local f="$ASK_SWEEP_TRANSCRIPTS/x-board/s.jsonl"
  message 'before the cut'
  printf '{"type":"user","trunc\n' >> "$f"
  message 'after the cut'
  mkdir -p "$ASK_SWEEP_TRANSCRIPTS/x-nocwd"
  echo '{"type":"summary"}' > "$ASK_SWEEP_TRANSCRIPTS/x-nocwd/s.jsonl"
  touch -d '1 hour ago' "$ASK_SWEEP_TRANSCRIPTS/x-nocwd/s.jsonl"
  answer
  run "$SWEEP" run
  assert_success
  assert_output --partial '1 transcripts (1 unreadable, 2 new messages)'
  run cat "$NOTES_FIXTURE/prompt.board"
  assert_output --partial 'after the cut'
}

@test "a cwd-less transcript beside a good one does not hide its dir, and none readable is FAILED" {
  message 'add a slide'
  echo '{"type":"summary"}' > "$ASK_SWEEP_TRANSCRIPTS/x-board/a.jsonl"
  touch -d '1 hour ago' "$ASK_SWEEP_TRANSCRIPTS/x-board/a.jsonl"
  answer
  run "$SWEEP" run
  assert_success
  assert_output --partial '2 transcripts (0 unreadable, 1 new messages)'
  rm "$ASK_SWEEP_TRANSCRIPTS/x-board/s.jsonl"
  run "$SWEEP" run
  assert_failure
  assert_output --partial '0 transcripts (1 unreadable'
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" FAILED
}

@test "a missed ask is filed with its quote, and a small clear one joins the downtime queue" {
  message 'add a slide to the gym' board '40 hours ago'
  message 'and something else'
  answer '{"quote":"add a slide","row":"feat(gym): add a slide","tier":2,"size":"S","done_is_stated":true,"human_only":false}' \
         '{"quote":"new town","row":"feat(town): build a town","tier":2,"size":"L","done_is_stated":false,"human_only":false}' \
         '{"quote":"retune ci","row":"ci(build): tune ci","tier":3,"size":"S","done_is_stated":true,"human_only":false}'
  run "$SWEEP" run
  assert_success
  # the quoted message's own day; a quote found in no message gets the newest one's
  assert_called "feat(gym): add a slide; asked $(date -u -d '40 hours ago' +%m-%d) \"add a slide\" #tier/2 #size/s #worker/requested"
  assert_called "feat(town): build a town; asked $TODAY \"new town\" #tier/2 #size/l"
  assert_not_called "build a town; asked $TODAY \"new town\" #tier/2 #size/l #worker"
  assert_not_called "tune ci; asked $TODAY \"retune ci\" #tier/3 #size/s #worker"
  assert_not_called '#requested'
  # negative control: no plan is filed from here any more (ar-5605)
  assert_not_called 'agent-queue'
}

@test "a human-only ask goes on the human sheet, never the agent board" {
  message 'buy the clip pack'
  answer '{"quote":"buy it","row":"buy the clip pack","tier":2,"size":"S","done_is_stated":true,"human_only":true}'
  run "$SWEEP" run
  assert_called 'ptask board add --want ask --why upkeep buy the clip pack'
  assert_not_called 'ptask board --owner agent add buy'
}

@test "the same quote is not filed twice, whatever the model says on the next run" {
  message 'add a slide'
  answer '{"quote":"Add a slide","row":"gym: add a slide","tier":2,"size":"M"}'
  run "$SWEEP" run
  assert_called 'gym: add a slide'
  : > "$NOTES_FIXTURE/calls.log"
  answer '{"quote":"add a slide","row":"gym gets a slide","tier":2,"size":"M"}'
  run "$SWEEP" run
  assert_not_called 'slide'
}

@test "the run's cap holds, and the overflow is reported as a count" {
  export ASK_SWEEP_MAX=2
  message 'three things'
  answer '{"quote":"three","row":"feat(a): one","tier":2,"size":"M"}' '{"quote":"three","row":"feat(b): two","tier":2,"size":"M"}' \
         '{"quote":"three","row":"feat(c): three","tier":2,"size":"M"}'
  run "$SWEEP" run
  assert_success
  [ "$(grep -c ' add --want ask' "$NOTES_FIXTURE/calls.log")" -eq 2 ]
  assert_output --partial 'over the cap 1'
}

@test "machine messages, tool results and messages older than the lookback never reach the model" {
  local f="$ASK_SWEEP_TRANSCRIPTS/x-board/s.jsonl" ts
  message '<task-notification>done</task-notification>'
  ts="$(date -u -d '3 hours ago' +%FT%TZ)"
  jq -cn --arg c "$R/board" --arg ts "$ts" '{type: "user", cwd: $c, timestamp: $ts, message: {content: [{type: "tool_result", content: "x"}]}}' >> "$f"
  jq -cn --arg c "$R/board" --arg ts "$ts" '{type: "user", cwd: $c, isSidechain: true, timestamp: $ts, message: {content: "agent words"}}' >> "$f"
  message 'old words' board '3 days ago'
  run "$SWEEP" run
  assert_success
  [ ! -f "$NOTES_FIXTURE/model.log" ]
}

@test "a failed model call says so and records why" {
  message 'add a slide'
  echo 1 > "$NOTES_FIXTURE/model.rc"
  run "$SWEEP" run
  assert_failure
  assert_output --partial 'board: model call failed (exit 1)'
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" FAILED
  run tail -1 "$AGENTCTL_STATE_DIR/ask-sweep/activity.log"
  assert_output --partial 'why: board: model call failed (exit 1)'
}

@test "a notes with no row types asks no model and records why" {
  message 'add a slide'
  NO_ROW_TYPES=1 stub notes 'printf "notes %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = row ] && exit 2; exit 0'
  run "$SWEEP" run
  assert_failure
  assert_output --partial 'board: notes row types failed'
  [ ! -f "$NOTES_FIXTURE/model.log" ]
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" FAILED
}

@test "a budget stop is BLOCKED with its reason, and the board is asked again next run" {
  message 'add a slide'
  echo 75 > "$NOTES_FIXTURE/model.rc"
  run "$SWEEP" run
  assert_failure 75
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" BLOCKED
  run tail -1 "$AGENTCTL_STATE_DIR/ask-sweep/activity.log"
  assert_output --regexp 'outcome=BLOCKED budget: .*why: board: stopped at its budget'
  [ ! -s "$ASK_SWEEP_DIR/since/board" ]
  rm "$NOTES_FIXTURE/model.rc"; answer '{"quote":"add a slide","row":"gym: add a slide","tier":2,"size":"M"}'
  run "$SWEEP" run
  assert_success
  assert_called 'gym: add a slide'
}

@test "a budget stop on one board and a failed call on another is FAILED, exit 1" {
  message 'add a slide'
  message 'two words' two
  printf 'p\t1\tk\t- [ ] a two row\n' > "$NOTES_FIXTURE/ptask.two.list"
  echo 75 > "$NOTES_FIXTURE/model.rc.board"
  echo 1 > "$NOTES_FIXTURE/model.rc.two"
  run "$SWEEP" run
  assert_failure 1
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/ask-sweep/last-outcome")" FAILED
}

@test "one call per board with its own rows and checkout; a client repo and a repo with no board are never read" {
  message 'board words'
  message 'two words' two
  message 'client words' work
  message 'loose words' loose
  printf 'p\t1\tk\t- [ ] a two row\n' > "$NOTES_FIXTURE/ptask.two.list"
  stub notes 'printf "notes %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ "$1 $2" = "ptask two" ] && [ "$3 $4" = "--owner agent" ] && cat "$NOTES_FIXTURE/ptask.two.list"; exit 0'
  answer
  run "$SWEEP" run
  assert_success
  assert_equal "$(sort "$NOTES_FIXTURE/model.log" | paste -sd,)" 'board,two'
  run cat "$NOTES_FIXTURE/prompt.two"
  assert_output --partial '"two words"'
  assert_output --partial $'## Row types\nfeat fix chore'
  assert_output --partial 'a two row'
  refute_output --partial 'board words'
  run cat "$NOTES_FIXTURE/prompt.board" "$NOTES_FIXTURE/prompt.two"
  refute_output --partial 'client words'
  refute_output --partial 'loose words'
  # Merged PRs come from the PR store, one read per repo of the board, and never from gh.
  assert_equal "$(awk '{print $2}' "$NOTES_FIXTURE/store.log" | sort -u | paste -sd,)" "o/board,o/two"
  grep -q ' --state merged --since ' "$NOTES_FIXTURE/store.log"
  [ ! -e "$NOTES_FIXTURE/gh.log" ]
  run cat "$NOTES_FIXTURE/prompt.two"
  assert_output --partial $'## Merged PRs\nfix(two): the merged one'
  refute_output --partial 'old, only touched'   # updated since the floor, merged long before it
}

@test "a Forgejo-canonical repo whose origin is its GitHub mirror is read under its Forgejo key" {
  # gungan's shape: origin the GitHub mirror, a forgejo remote on a listed host, the marker committed.
  export SO_FORGEJO_HOSTS=git.example.test
  git -C "$R/board" remote add forgejo https://git.example.test/o/board.git
  mkdir -p "$R/board/.forgejo/workflows" && : >"$R/board/.forgejo/workflows/mirror-to-github.yaml"
  message 'board words'
  answer
  run "$SWEEP" run
  assert_success
  assert_equal "$(awk '{print $2}' "$NOTES_FIXTURE/store.log" | sort -u | paste -sd,)" "git.example.test/o/board"
  [ ! -e "$NOTES_FIXTURE/gh.log" ]
}

@test "a repo the PR store cannot answer for is said, and the board is still asked" {
  message 'board words'
  ss_script 'echo "stale" >&2; exit 1'
  answer
  run "$SWEEP" run
  assert_success
  assert_output --partial 'o/board: the PR store cannot answer, its merged PRs are not read'
  assert_equal "$(cat "$NOTES_FIXTURE/model.log")" board
  [ ! -e "$NOTES_FIXTURE/gh.log" ]
}

# 2026-11-23 (ar-4669): told "one short lowercase word", the model filed areas like cluster and
# gameplay, and the nightly --link pass swapped 25 of them to a system id, each a scored miss.
@test "each board's prompt names its systems, the area vocabulary; a board with none gets an empty list" {
  message 'board words'
  message 'two words' two
  stub project-stage-check '[ "$1 $2" = "two --list" ] && printf "ci\tdoc\t\tBuild\nviews\tdoc\thub,waybar\tViews\n"; exit 0'
  answer
  run "$SWEEP" run
  assert_success
  run cat "$NOTES_FIXTURE/prompt.two"
  assert_output --partial $'## Systems\ntwo: ci, views (also: hub=views, waybar=views)'
  assert_equal "$(tail -n 1 "$NOTES_FIXTURE/prompt.board")" '## Systems'
}

@test "a board whose open rows pass 128 KiB still reaches the model: the prompt goes on stdin" {
  # 2026-11-12: agent-runtime's 780 open rows made one argument too long (E2BIG, exit 126).
  message 'two words' two
  awk -v pad="$(printf 'x%.0s' {1..90})" 'BEGIN { for (i = 1; i <= 3000; i++) printf "p\t%d\tk\t- [ ] row %d %s\n", i, i, pad }' > "$NOTES_FIXTURE/ptask.two.list"
  stub notes 'printf "notes %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ "$1 $2" = "ptask two" ] && [ "$3 $4" = "--owner agent" ] && cat "$NOTES_FIXTURE/ptask.two.list"; exit 0'
  answer
  run "$SWEEP" run
  assert_success
  refute_output --partial 'model call failed'
  [ "$(wc -c < "$NOTES_FIXTURE/prompt.two")" -gt 131072 ] || fail "the fixture never passed the argument cap"
}

@test "a second run with nothing new makes no call; a new message asks only its board" {
  message 'board words'
  message 'two words' two
  answer
  run "$SWEEP" run
  assert_success
  : > "$NOTES_FIXTURE/model.log"
  run "$SWEEP" run
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ]
  message 'more two words' two '30 minutes ago'
  run "$SWEEP" run
  assert_equal "$(cat "$NOTES_FIXTURE/model.log")" two
  run cat "$NOTES_FIXTURE/prompt.two"
  assert_output --partial 'more two words'
  refute_output --partial '"two words"'
}

@test "a failed board keeps its watermark while the others move" {
  message 'board words'
  message 'two words' two
  answer
  echo 1 > "$NOTES_FIXTURE/model.rc.two"
  run "$SWEEP" run
  assert_failure
  [ -s "$ASK_SWEEP_DIR/since/board" ]
  [ ! -e "$ASK_SWEEP_DIR/since/two" ]
}

@test "messages over the byte cap wait, oldest first, for the next run" {
  export ASK_SWEEP_MSG_BYTES=30
  message 'first words here' board '5 hours ago'
  message 'second words here' board '4 hours ago'
  answer
  run "$SWEEP" run
  assert_success
  assert_output --partial 'board: 1 messages wait for the next run'
  run cat "$NOTES_FIXTURE/prompt.board"
  assert_output --partial 'first words'
  refute_output --partial 'second words'
  run "$SWEEP" run
  run cat "$NOTES_FIXTURE/prompt.board"
  assert_output --partial 'second words'
  refute_output --partial 'first words'
}

@test "--dry-run prints what it would file and writes nothing" {
  message 'add a slide'
  answer '{"quote":"add a slide","row":"feat(gym): add a slide","tier":2,"size":"M"}'
  run "$SWEEP" run --dry-run
  assert_success
  assert_output --partial 'would file [board] feat(gym): add a slide'
  assert_not_called ' add '
}

