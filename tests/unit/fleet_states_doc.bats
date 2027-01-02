#!/usr/bin/env bats
# The bucket table in .local/src/docs/fleet-states.md is the one definition of every fleet-sessions
# bucket. This guard reads it as text and fails when (a) the bucket words fleet-sessions emits differ
# from the table's, (b) a row lacks an actor, action or pinning test, (c) a pinning test name has no
# `@test`, or (d) a row whose actor is the shepherd is missing from fleet-shepherd's due functions.
# The close table there drives the close flow's checks: (e) its Step ids and verdict words, in order,
# must be the `// step:<id>` tagged branches of `verdict` in src/sessions/close.rs.
# The Owners rows (.config/fact-owners/owners.json) name one writer per shared fact; `.local/bin/fact-owners check` reads them (f) its
# forbidden copy matches nothing outside the writer file, (g) the writer functions (shell or Rust)
# exist and take the lock the row names, (h) its pins exist (a bats @test, or a Rust test fn), (i) the
# generated rules of .config/fact-owners/rules.json find no vocabulary list, raw two-field read or
# untagged schema field outside a row's home, and (j) every known copy is Debt naming an open row,
# with the count equal to `debt_pinned`. A writer or pin spelled `private:<...>` resolves in
# the private repo ($DOTFILES_PRIVATE), and is skipped where that repo is not checked out (public CI).
# Each check takes its files as arguments, so the negative controls run it on a broken copy.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/private'
  load '../helpers/tool_text'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  DOC="$REPO_ROOT/.local/src/docs/fleet-states.md"
  OWNERS="$REPO_ROOT/.config/fact-owners/owners.json"
  SESSIONS="$(rust_text sessions/bucket.rs sessions/rows.rs)"   # the classifier (ar-8094) and the NIGHTLY rows (P111)
  VOCAB="$REPO_ROOT/.local/src/fleet/src/sessions/conf.rs"      # the bucket vocabulary
  SHEPHERD="$REPO_ROOT/.local/src/fleet/src/shepherd"   # the due lines: due.rs and checks.rs
  CLOSE_RS="$REPO_ROOT/.local/src/fleet/src/sessions/close.rs"
  PRIVATE="${DOTFILES_PRIVATE:-$HOME/.dotfiles-private}"
}

# rows <doc> -> bucket, actor, action and pinned, one row of the bucket table per line, split by
# \037: a tab is whitespace to `read`, so an empty cell between two would vanish
rows() {
  awk -F'|' '/^\| Bucket \| Entry facts/ {t = 1; next}
    t && /^\| ---/ {next}
    t && !/^\|/ {exit}
    t { for (i = 2; i <= 7; i++) gsub(/^ +| +$/, "", $i); print $2 "\037" $5 "\037" $6 "\037" $7 }' "$1"
}

# emitted <fleet-sessions' Rust> -> each bucket word it prints: a string that opens with one (`"WORKING busy"`,
# `format!("STALLED ...`, `"NIGHTLY\t...`)
emitted() { grep -oE '"[A-Z]{4,}( |\\t)' "$1" | grep -oE '[A-Z]{4,}' | sort -u; }

check_words() { # <doc> <fleet-sessions' Rust>
  diff <(rows "$1" | cut -d$'\037' -f1 | sort -u) <(emitted "$2") || { echo "table (<) and fleet-sessions (>) differ"; return 1; }
}

check_cells() { # <doc>
  local b actor action pinned bad=0
  [ "$(rows "$1" | wc -l)" -gt 0 ] || { echo "no bucket table in $1"; return 1; }
  while IFS=$'\037' read -r b actor action pinned; do
    for c in actor action pinned; do [ -n "${!c}" ] || { echo "$b: no $c"; bad=1; }; done
    [[ "$pinned" == *'`'* ]] || { echo "$b: pinned names no test"; bad=1; }
  done < <(rows "$1")
  return "$bad"
}

# pins_missing: reads "<row> US <test name>" lines and prints one for each name no `@test` has;
# a bare snake_case name may instead be a Rust test, `fn <name>()` under .local/src
# a `private:<name>` pin is a quoted test name in the private repo's tests/*.sh, unchecked without that repo
pins_missing() {
  local b name bad=0
  while IFS=$'\037' read -r b name; do
    if [[ $name == private:* ]]; then
      has_private || continue
      grep -rqF --include='*.sh' "\"${name#private:}\"" "$PRIVATE/tests/" && continue
      echo "$b: no private test \"${name#private:}\""; bad=1; continue
    fi
    grep -rqF --include='*.bats' "@test \"$name\"" "$REPO_ROOT/tests/" && continue
    [[ "$name" =~ ^[a-z0-9_]+$ ]] && grep -rqE --include='*.rs' "^\s*fn $name\(\)" "$REPO_ROOT/.local/src/" && continue
    echo "$b: no @test \"$name\""; bad=1
  done
  return "$bad"
}

# pin_lines <col> -> "<first cell> US <code span>" for each code span in cell <col> of \037 rows
pin_lines() { awk -F'\037' -v c="$1" '{ n = split($c, p, "`"); for (i = 2; i <= n; i += 2) print $1 "\037" p[i] }'; }

check_pinned() { rows "$1" | pin_lines 4 | pins_missing; } # <doc>

# The due lines (the Rust store's due.rs and checks.rs) read a bucket by its quoted name, or, for a
# finished one (fleet-sessions' BUCKET_FINISHED, the state document's vocab.finished), through the
# document's `finished`. Comments and the test module are not read.
check_shepherd() { # <doc> <shepherd crate dir> <conf.rs>
  local b bad=0 body fin f
  body="$(for f in "$2/due.rs" "$2/checks.rs"; do awk '/^#\[cfg\(test\)\]/ {exit} {print}' "$f"; done | grep -v '^[[:space:]]*//')"
  fin=" $(sed -n 's/^ *pub const BUCKET_FINISHED: .*= \[\(.*\)\];$/\1/p' "$3" | tr -d '",') "
  while IFS= read -r b; do
    grep -qF "\"$b\"" <<<"$body" && continue
    [[ "$fin" == *" $b "* ]] && grep -qw finished <<<"$body" && continue
    echo "$b: its actor is the shepherd, but no due function reads it"; bad=1
  done < <(rows "$1" | awk -F'\037' 'tolower($2) ~ /shepherd/ {print $1}')
  return "$bad"
}

# close_rows <doc> -> "<step> <verdict>" for each row of the close table, in order: the Step cell
# without its backticks and the first word of the Verdict cell
close_rows() {
  awk -F'|' '/^\| Step \| Group \| Facts \| Verdict \|/ {t = 1; next}
    t && /^\|---/ {next}
    t && !/^\|/ {exit}
    t { gsub(/[` ]/, "", $2); v = $5; sub(/^ +/, "", v); match(v, /^[a-z]+/); print $2, substr(v, 1, RLENGTH) }' "$1"
}

# close_tags <close.rs> -> "<step> <verdict>" for each branch of the chain (`fn stays_open`, then
# `fn verdict`), in order: its `// step:<id>` tag and the first keep(, after( or now( from that line on,
# up to the `}` that closes its function
close_tags() {
  awk '/^fn (stays_open|verdict)\(/ {on = 1}
    !on {next}
    match($0, /\/\/ step:[a-z0-9-]+/) { if (id != "") print id, v; id = substr($0, RSTART + 8, RLENGTH - 8); v = "" }
    id != "" && v == "" && match($0, /(keep|after|now)\(/) { v = substr($0, RSTART, RLENGTH - 1) }
    /^}/ { if (id != "") print id, v; id = ""; on = 0 }' "$1"
}

check_steps() { # <doc> <close.rs>
  [ "$(close_rows "$1" | wc -l)" -gt 0 ] || { echo "no close table in $1"; return 1; }
  diff <(close_rows "$1") <(close_tags "$2") || { echo "close table (<) and close.rs step tags (>) differ"; return 1; }
}

# The Owners rows are checked by .local/bin/fact-owners, the one checker (this file is its CI run). These wrappers hand it this test's PRIVATE (a stand-in repo in the negative controls) and
# keep each check's output for the assertions below.
FACT_OWNERS() { DOTFILES_PRIVATE="$PRIVATE" "$REPO_ROOT/.local/bin/fact-owners" "$@"; }

# owned_files -> every tracked file the forbidden copies are checked in, from fact-owners
owned_files() { FACT_OWNERS files; }

check_owner_cells() { out=$(FACT_OWNERS check --owners "$1" --cells) || { echo "$out"; return 1; }; } # <owners.json>
check_owner_pins() { out=$(FACT_OWNERS check --owners "$1" --pins) || { echo "$out"; return 1; }; } # <owners.json>
check_owner_copies() { # <owners.json> <file>...
  local owners=$1 out; shift
  out=$(FACT_OWNERS check --owners "$owners" --copies "$@") || { echo "$out"; return 1; }
}

# owner_sed <fact prefix> <sed command>: owners.json with the command run on one row's lines only, from its
# "fact" line to the brace that closes it (each field is one line, as the file is written)
owner_sed() { sed "/\"fact\": \"$1/,/^    }/ $2" "$OWNERS"; }

@test "the bucket table names exactly the buckets fleet-sessions emits" {
  run check_words "$DOC" "$SESSIONS"
  assert_success
  assert_equal "$(rows "$DOC" | cut -d$'\037' -f1 | paste -sd' ')" "PARKED NEEDS STALLED WORKING LANDED DONE CHAT NIGHTLY SHARED CHECKOUT"
}

@test "every bucket row has an actor, an action and a pinning test that exists" {
  run check_cells "$DOC"
  assert_success
  run check_pinned "$DOC"
  assert_success
}

@test "every bucket the shepherd acts on is read by one of its due functions" {
  run check_shepherd "$DOC" "$SHEPHERD" "$VOCAB"
  assert_success
}

@test "negative controls: a stray bucket word, a missing row, an empty cell, a dead test name, an unread bucket and an unread finished set all fail" {
  local t="$BATS_TEST_TMPDIR"
  { cat "$SESSIONS"; echo '  "UNCLEAR stray"'; } > "$t/sessions"
  run check_words "$DOC" "$t/sessions"
  assert_failure
  assert_output --partial '> UNCLEAR'
  grep -v '^| CHAT |' "$DOC" > "$t/no-chat.md"
  run check_words "$t/no-chat.md" "$SESSIONS"
  assert_failure
  assert_output --partial '> CHAT'
  sed '/^| LANDED |/ s/| The quiet timer, then fleet-dispatch reap |/| |/' "$DOC" > "$t/no-actor.md"
  run check_cells "$t/no-actor.md"
  assert_failure
  assert_output 'LANDED: no actor'
  sed -E '/^\| CHAT \|/ s/gets no pass line/gets a pass line/' "$DOC" > "$t/dead.md"
  run check_pinned "$t/dead.md"
  assert_failure
  assert_output --partial 'CHAT: no @test "a CHAT row gets a pass line'
  mkdir "$t/shepherd" "$t/no-finished"
  for f in due checks; do sed -E 's/"CHAT"/"CHATTY"/g' "$SHEPHERD/$f.rs" > "$t/shepherd/$f.rs"; done
  run check_shepherd "$DOC" "$t/shepherd" "$VOCAB"
  assert_failure
  assert_output 'CHAT: its actor is the shepherd, but no due function reads it'
  for f in due checks; do sed -E 's/doc\.finished\(r\)/false/' "$SHEPHERD/$f.rs" > "$t/no-finished/$f.rs"; done
  run check_shepherd "$DOC" "$t/no-finished" "$VOCAB"
  assert_failure
  assert_output --partial 'DONE: its actor is the shepherd, but no due function reads it'
}

@test "the close table's step ids and verdicts, in order, are the tagged branches of the close verdict" {
  run check_steps "$DOC" "$CLOSE_RS"
  assert_success
}

@test "negative controls: an untagged branch, a renamed step, a moved verdict and a doc with no close table all fail" {
  local t="$BATS_TEST_TMPDIR"
  sed '/\/\/ step:held$/d' "$CLOSE_RS" > "$t/untagged"
  run check_steps "$DOC" "$t/untagged"
  assert_failure
  assert_output --partial 'close table (<) and close.rs step tags (>) differ'
  sed 's/^| `held` |/| `kept` |/' "$DOC" > "$t/renamed.md"
  run check_steps "$t/renamed.md" "$CLOSE_RS"
  assert_failure
  assert_output --partial '< kept keep'
  sed '/^| `dialog` |/ s/| keep |$/| now |/' "$DOC" > "$t/moved.md"
  run check_steps "$t/moved.md" "$CLOSE_RS"
  assert_failure
  assert_output --partial '< dialog now'
  : > "$t/empty.md"
  run check_steps "$t/empty.md" "$CLOSE_RS"
  assert_failure
  assert_output --partial 'no close table'
}

@test "every Owners row names a writer that exists, a lock it takes, and pinning tests that exist" {
  has_private || echo "# private: rows unchecked, no checkout at $PRIVATE" >&3
  run check_owner_cells "$OWNERS"
  assert_success
  run check_owner_pins "$OWNERS"
  assert_success
}

@test "no Owners row's forbidden copy appears outside its writer" {
  mapfile -t files < <(owned_files)
  run check_owner_copies "$OWNERS" "${files[@]}"
  assert_success
}

@test "negative controls: a planted copy, a missing writer, a lock a writer skips, a bad pattern and a dead pin all fail" {
  local t="$BATS_TEST_TMPDIR"
  mapfile -t files < <(owned_files)
  printf ': "${WAKE_SETTLE_MIN:=3}"\n' > "$t/wake-pace.sh"
  printf 'c="$HOME/.config/claude-acct/pace.conf"\n' > "$t/reader"
  printf 'if grep -q %s "$plan"; then :; fi\n' "'^- \\[-\\]'" > "$t/agent-land"
  # the copies P5 deleted: hub capacity's own origin test and Home's own ETA clock
  printf '%s\n' '.filter(|s| s["item"]["origin"].as_str() == Some("run"))' > "$t/capacity.rs"
  printf '%s\n' '    (Some(e), Some(n)) if e < n' > "$t/home.rs"
  # the copy P14 deleted: session-outcomes's own CI-poll regex beside time-use.conf
  printf '%s\n' '  def ci_poll: "\\bgh\\s+(run\\s+(view|watch|list)|pr\\s+checks)\\b";' > "$t/outcomes.sh"
  # the copies the finished-vocab fix deleted: hub-core's own finished set, in both spellings
  printf '%s\n' '    let done = rows.iter().filter(|r| r.bucket == "DONE").count();' > "$t/cards.rs"
  printf '%s\n' '    !matches!(self.bucket.as_str(), "NEEDS" | "STALLED" | "DONE" | "PARKED")' > "$t/table.rs"
  # the copy the parked-ask fix deleted: fleet-sessions' own pending test, which counted a parked ask
  printf '%s\n' '$0 == "status: pending" { p = 1 }' > "$t/asks"
  # the admission, typed-prompt and project-name rows: a second admission test, a prefix test of its own, agent-panel's old strip
  printf 'pull_ok() { true; }\n[ -n "${AGENT_QUEUE_PULL:-}" ]\n' > "$t/filer"
  printf '%s\n' '    if s.startswith(("Answer to ask", "x")):' > "$t/recall"
  printf '%s\n' 'fn strip_agent_suffix(s: &str) -> &str { s }' > "$t/render.rs"
  # the default-branch row: fleet-assess's own symref read and agent-codex's origin/HEAD with a guessed fallback, deleted for merge_proof_ref
  printf '%s\n' '  base="$(git -C "$dir" symbolic-ref --short refs/remotes/origin/HEAD 2>/dev/null || echo origin/main)"' \
    '  trunk=$(git rev-parse -q --verify refs/remotes/origin/HEAD >/dev/null && echo origin/HEAD || echo origin/main)' > "$t/branch"
  # the copies #2845 deleted: phone.rs's own waiting (three kinds counted apart from Home::waiting) and its
  # own kind split; line 2 is the need-split shape, a second Home::split
  printf '%s\n' '        .filter(|n| matches!(n.kind, Kind::Ask | Kind::Session | Kind::Queue))' \
    '        self.needs.iter().filter(|need| need.need == *k).count(),' \
    '    let of = |k: Kind| waiting.iter().filter(|n| n.kind == k).count();' > "$t/phone.rs"
  # the stale-age copies the one conf replaced: the minutes env default, and a literal beside hub-core's const
  printf '%s\n' '  [ "$age" -le "${FLEET_STATE_STALE_MIN:-5}" ]' 'pub const FLEET_STATE_STALE_SECS: i64 = 300;' > "$t/stale"
  # the buckets row: a view that computes a session's bucket again in place of reading the document
  printf '%s\n' '    let b = bucket_step(&cells, "", &tail, &reads).bucket;' > "$t/view.rs"
  run check_owner_copies "$OWNERS" "${files[@]}" "$t/view.rs" "$t/wake-pace.sh" "$t/reader" "$t/agent-land" "$t/capacity.rs" "$t/home.rs" "$t/filer" "$t/recall" "$t/render.rs" "$t/asks" "$t/cards.rs" "$t/table.rs" "$t/outcomes.sh" "$t/branch" "$t/stale" "$t/phone.rs"
  assert_failure
  assert_output --partial "$t/view.rs:1:"
  assert_output --partial "The pace numbers"
  assert_output --partial "$t/wake-pace.sh:"
  assert_output --partial "$t/reader:1:"
  assert_output --partial "A plan's phases"
  assert_output --partial "$t/agent-land:1:"
  assert_output --partial "Who started a session or item"
  assert_output --partial "$t/capacity.rs:1:"
  assert_output --partial "Whether a session's open plan phase is overdue"
  assert_output --partial "$t/home.rs:1:"
  assert_output --partial "Which command is a test run or a CI poll"
  assert_output --partial "$t/outcomes.sh:1:"
  assert_output --partial "Whether an ask is pending"
  assert_output --partial "$t/asks:1:"
  assert_output --partial "$t/filer:1:"
  assert_output --partial "$t/filer:2:"
  assert_output --partial "$t/recall:1:"
  assert_output --partial "The Needs you count"
  assert_output --partial "$t/phone.rs:1:"
  assert_output --partial "$t/phone.rs:2:"
  assert_output --partial "$t/phone.rs:3:"
  assert_output --partial "$t/render.rs:1:"
  assert_output --partial "A repo's default branch"
  assert_output --partial "$t/branch:1:"
  assert_output --partial "$t/branch:2:"
  assert_output --partial "Which buckets are finished"
  assert_output --partial "$t/cards.rs:1:"
  assert_output --partial "$t/table.rs:1:"
  assert_output --partial "How old the state document may be"
  assert_output --partial "$t/stale:1:"
  assert_output --partial "$t/stale:2:"
  owner_sed 'Who parked' 's/`.local\/src\/fleet\/src\/acct\/park\/flow.rs:run`/`.local\/src\/fleet\/src\/acct\/park\/flow.rs:runs`/' > "$t/no-writer.json"
  run check_owner_cells "$t/no-writer.json"
  assert_failure
  assert_output --partial '.local/src/fleet/src/acct/park/flow.rs has no function runs'
  owner_sed 'Who parked' 's/park\/sys.rs:take`/park\/sys.rs:release`/' > "$t/no-lock.json"
  run check_owner_cells "$t/no-lock.json"
  assert_failure
  assert_output --partial 'its lock release takes no flock'
  owner_sed 'Who parked' 's/unpark.rs:cmd_unpark`/unpark.rs:ledger_session`/' > "$t/skips.json"
  run check_owner_cells "$t/skips.json"
  assert_failure
  assert_output --partial 'ledger_session does not take its lock take'
  owner_sed 'One shepherd pass' 's/cmd_run\\\\(ctx`/cmd_run(ctx`/' > "$t/bad-re.json"
  run check_owner_copies "$t/bad-re.json" "${files[@]}"
  assert_failure
  assert_output --partial 'is not a valid regex: '
  assert_output --partial 'cmd_run(ctx'
  owner_sed 'One shepherd pass' 's/exits 75 having sampled nothing/exits 75/' > "$t/dead.json"
  run check_owner_pins "$t/dead.json"
  assert_failure
  assert_output --partial 'past FLEET_SHEPHERD_CHECK_WAIT exits 75"'
}

@test "negative controls for a constant writer: a renamed constant and a jq def planted outside its lib both fail" {
  local t="$BATS_TEST_TMPDIR" row='Whether the human asked for this work'
  owner_sed "$row" "s/human-ask.sh:HUMAN_ASK_JQ\`/human-ask.sh:HUMAN_ASK_JQS\`/" > "$t/no-const.json"
  run check_owner_cells "$t/no-const.json"
  assert_failure
  assert_output --partial '.local/lib/human-ask.sh has no function HUMAN_ASK_JQS'
  mapfile -t files < <(owned_files)
  printf '%s\n' "ASK='def human_ask: true;'" > "$t/twin"
  run check_owner_copies "$OWNERS" "${files[@]}" "$t/twin"
  assert_failure
  assert_output --partial "$t/twin:1:"
}

@test "negative controls for a Rust writer: a planted raw typer, a missing fn, a fn that skips the lock, a lock with no flock and a dead Rust pin all fail" {
  local t="$BATS_TEST_TMPDIR" row='Keystrokes into a Claude pane'
  mapfile -t files < <(owned_files)
  # main's close_sample line (fleet-shepherd before P9)
  printf '%s\n' '    if tmux -L "$server" send-keys -t "$pane" -l "$cmd" && tmux -L "$server" send-keys -t "$pane" Enter; then' > "$t/typer"
  run check_owner_copies "$OWNERS" "${files[@]}" "$t/typer"
  assert_failure
  assert_output --partial 'Keystrokes into a Claude pane'
  assert_output --partial "$t/typer:1:"
  owner_sed "$row" "s/send.rs:message\`/send.rs:messages\`/" > "$t/no-fn.json"
  run check_owner_cells "$t/no-fn.json"
  assert_failure
  assert_output --partial '.local/src/agent-core/src/send.rs has no function messages'
  owner_sed "$row" "s/send.rs:message\` (/send.rs:message\` (also \`deliver\`; /" > "$t/rs-skips.json"
  run check_owner_cells "$t/rs-skips.json"
  assert_failure
  assert_output --partial 'deliver does not take its lock lock_pane'
  owner_sed "$row" "s/dialog.rs:answer_in/dialog.rs:answer/" > "$t/rs-other-file.json"
  run check_owner_cells "$t/rs-other-file.json"
  assert_failure
  assert_output --partial 'answer does not take its lock lock_pane'
  owner_sed "$row" "s/\"lock\": \"\`lock_pane\`\"/\"lock\": \"\`pane_key\`\"/" > "$t/rs-no-lock.json"
  run check_owner_cells "$t/rs-no-lock.json"
  assert_failure
  assert_output --partial 'its lock pane_key takes no flock'
  owner_sed "$row" "s/then_goes\`/then_goes_now\`/" > "$t/rs-dead.json"
  run check_owner_pins "$t/rs-dead.json"
  assert_failure
  # Only the tail: the whole name in quotes here would be the @test the check finds.
  assert_output --partial 'finish_then_goes_now"'
}

@test "negative controls for a private writer: a planted key reader, a missing fn, a fn that skips the lock, a lock with no flock and a dead private pin all fail; with no private checkout the row is skipped" {
  local t="$BATS_TEST_TMPDIR" row='One page per fact' w
  # A stand-in private repo, so this runs where the real one is not checked out.
  PRIVATE="$t/priv"; w="$PRIVATE/.local/bin/agent-notify"
  git init -q "$PRIVATE"; mkdir -p "$PRIVATE/.local/bin" "$PRIVATE/tests"
  printf '%s\n' 'KEYS="$LEDGER.keys"' 'ledger_lock() {' '  flock -w 5 9' '}' 'record_page() {' '  ledger_lock' '}' > "$w"
  printf 'same "%s"\n' 'a repeat inside the window buzzes once' 'two pages with one key raised at once buzz once' 'a lock it cannot take says so' 'a page no channel took and nothing spooled gives its key back: the retry is news' > "$PRIVATE/tests/agent-notify.sh"
  run check_owner_cells "$OWNERS"
  assert_success
  run check_owner_pins "$OWNERS"
  assert_success
  printf 'k="$HOME/.local/state/agent-notify/log.keys"\n' > "$t/reader"
  run check_owner_copies "$OWNERS" "$w" "$t/reader"
  assert_failure
  assert_output --partial 'One page per fact'
  assert_output --partial "$t/reader:1:"
  refute_output --partial "$w:"
  owner_sed "$row" "s/agent-notify:record_page\`/agent-notify:record_pages\`/" > "$t/no-fn.json"
  run check_owner_cells "$t/no-fn.json"
  assert_failure
  assert_output --partial '.local/bin/agent-notify has no function record_pages'
  printf '%s\n' 'ledger_lock() {' '  flock -w 5 9' '}' 'record_page() {' '  dedupe_page' '}' > "$w"
  run check_owner_cells "$OWNERS"
  assert_failure
  assert_output --partial 'record_page does not take its lock ledger_lock'
  printf '%s\n' 'ledger_lock() {' '  :' '}' 'record_page() {' '  ledger_lock' '}' > "$w"
  run check_owner_cells "$OWNERS"
  assert_failure
  assert_output --partial 'its lock ledger_lock takes no flock'
  owner_sed "$row" "s/private:a lock it cannot take says so/private:a lock it cannot take says so twice/" > "$t/dead.json"
  run check_owner_pins "$t/dead.json"
  assert_failure
  assert_output --partial 'no private test "a lock it cannot take says so twice"'
  PRIVATE="$t/absent"
  run check_owner_cells "$t/no-fn.json"
  assert_success
  run check_owner_pins "$t/dead.json"
  assert_success
}

@test "the forbidden copies are looked for in skill scripts under .claude/ too, not only its hooks" {
  run owned_files
  assert_success
  assert_output --partial "/.claude/skills/workstreams/code-hygiene/scripts/find-slop.sh"
  assert_output --partial "/.claude/hooks/block-pip.py"
}

@test "the private repo's lib and skill scripts are looked in too, not only its bin" {
  local t="$BATS_TEST_TMPDIR"
  PRIVATE="$t/priv"
  git init -q "$PRIVATE"; mkdir -p "$PRIVATE/.local/bin" "$PRIVATE/.local/lib" "$PRIVATE/.claude/skills/s"
  for f in .local/bin/a .local/lib/private-lib.sh .claude/skills/s/feed.sh .claude/skills/s/SKILL.md; do : > "$PRIVATE/$f"; done
  git -C "$PRIVATE" add -A
  run owned_files
  assert_success
  assert_output --partial "$PRIVATE/.local/bin/a"
  assert_output --partial "$PRIVATE/.local/lib/private-lib.sh"
  assert_output --partial "$PRIVATE/.claude/skills/s/feed.sh"
  refute_output --partial "SKILL.md"
}

@test "negative controls for the re-review's gate gaps: a guessed branch loop, a harness prefix test either quote and a size capture or word list are found; the owner's loop and an interrupt count are not" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' '  for ref in main master develop; do' > "$t/branch"
  printf '%s\n' '  elif ($t | startswith("[Request interrupted")) then ""' > "$t/prefix"
  printf '%s\n' '    if "continued from a previous conversation" in t:' > "$t/compact.py"
  printf '%s\n' "    if t.startswith('[Request interrupted'):" > "$t/single.py"
  printf '%s\n' '  size="$(jq -r '"'"'(.task | capture("#size/(?<s>[sml])") | .s)'"'"')"' > "$t/capture"
  printf '%s\n' '  test("^[+-]#(urgent|size/[sml]|plan)$")' > "$t/words"
  printf '%s\n' '    .map_or(Val::None, |s| at(&["xs", "s", "m", "l", "xl"], s)),' > "$t/sizes.rs"
  printf '%s\n' '  (if ($c | startswith("[Request interrupted by user")) then .interrupts += 1 else . end)' > "$t/interrupts"
  run check_owner_copies "$OWNERS" "$REPO_ROOT/.local/src/agent-core/src/merge_proof.rs" "$t/branch" "$t/prefix" "$t/compact.py" "$t/single.py" "$t/capture" "$t/words" "$t/sizes.rs" "$t/interrupts"
  assert_failure
  for f in branch prefix compact.py single.py capture words sizes.rs; do assert_output --partial "$t/$f:1:"; done
  refute_output --partial "$t/interrupts"
  refute_output --partial "merge_proof.rs"
}

@test "negative controls for the landed predicate and the agentctl state dir: an ok-with-a-PR test and a read of the retired state name are found; the outcome stamp and the one-name default are not" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' '  jq '"'"'select(.status == "ok" and (.pr // "") != "")'"'"'' > "$t/landed"
  printf '%s\n' 'STATE_DIR="${AGENTCTL_STATE:-$HOME/.local/state/agentctl}"' > "$t/one-old"
  printf '%s\n' '  printf "%s" "${AGENTCTL_STATE_DIR:-${AGENTCTL_STATE:-$HOME/.local/state/agentctl}}"' > "$t/both"
  printf '%s\n' '        .or_else(|| env("AGENTCTL_STATE"))' > "$t/rust-old"
  printf '%s\n' 'STATE="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"' > "$t/one-new"
  run check_owner_copies "$OWNERS" "$REPO_ROOT/.local/src/fleet-store/src/queue/outcome.rs" "$t/landed" "$t/one-old" "$t/both" "$t/rust-old" "$t/one-new"
  assert_failure
  for f in landed one-old both rust-old; do assert_output --partial "$t/$f:1:"; done
  refute_output --partial "$t/one-new"
  refute_output --partial "outcome.rs:"
}

@test "fact-owners check passes on the real tree: every copy is owned or debt, the pin holds, the generated rules and schema tags hold" {
  run env DOTFILES_PRIVATE="$PRIVATE" "$REPO_ROOT/.local/bin/fact-owners" check
  assert_success
}

@test "negative controls for the generated rules: a fresh vocabulary list, a jq read of status and pr, a Python read, an owned writer's own read and a binary file are each found or left alone" {
  local t="$BATS_TEST_TMPDIR/tree" copies
  mkdir -p "$t/hub-core/src"
  # a bucket list spelled in a new Rust reader, the kind of copy that left LANDED out
  printf '%s\n' '    let done = ["NEEDS", "STALLED", "DONE", "LANDED"];' > "$t/hub-core/src/cards.rs"
  # the landed test in jq, and in Python, each in a file no row lists
  printf '%s\n' "jq -r 'select(.status == \"ok\" and .pr != null) | .slug'" > "$t/fresh-shipped"
  printf '%s\n' 'if item["status"] == "ok" and item.get("pr"):' > "$t/fresh-shipped.py"
  # two bucket words are not a list of the vocabulary
  printf '%s\n' 'let a = ["DONE", "STALLED"];' > "$t/hub-core/src/ok.rs"
  # a comment does not count
  printf '%s\n' '// ["NEEDS", "STALLED", "DONE"]' > "$t/hub-core/src/note.rs"
  # a word list that holds neither whole bucket set, pair maps and a then/else branch are not the vocabulary
  printf '%s\n' 'let a = ["NEEDS", "STALLED", "CHAT"];' > "$t/hub-core/src/subset.rs"
  printf '%s\n' '("bug", "NEEDS"),' '("fix", "STALLED"),' '("doc", "DONE"),' '("ops", "LANDED"),' > "$t/hub-core/src/pair.rs"
  printf '%s\n' 'x=$(if a; then echo "NEEDS"; else echo "DONE"; fi)' > "$t/hub-core/src/branch.rs"
  # a read of status that never compares it, next to a pr, is not the landed test
  printf '%s\n' "jq -r '.status, .pr' \"\$f\"" > "$t/no-compare"
  # a column roster that names a few kind words among many other names is not the kinds list
  printf '%s\n' '"section", "type", "title", "epic", "priority", "state", "when",' '"lane", "stage", "run", "hold", "pr", "ci", "stuck",' > "$t/hub-core/src/columns.rs"
  # a binary file (a NUL in its first 8000 bytes) is skipped as grep -I skips it, even with the list in it
  printf '\0%s\n' '    let done = ["NEEDS", "STALLED", "DONE", "LANDED"];' > "$t/hub-core/src/blob.rs"
  run env DOTFILES_PRIVATE="$PRIVATE" "$REPO_ROOT/.local/bin/fact-owners" check --generated "$t/hub-core/src/cards.rs" "$t/fresh-shipped" "$t/fresh-shipped.py" "$t/hub-core/src/ok.rs" "$t/hub-core/src/note.rs" "$t/hub-core/src/subset.rs" "$t/hub-core/src/pair.rs" "$t/hub-core/src/branch.rs" "$t/no-compare" "$t/hub-core/src/columns.rs" "$t/hub-core/src/blob.rs"
  assert_failure
  assert_output --partial "buckets: a copy outside its home"
  assert_output --partial "$t/hub-core/src/cards.rs:1: a list of 4 session-bucket words"
  assert_output --partial "landed: a copy outside its home"
  assert_output --partial "$t/fresh-shipped:1: reads status and pr|merged together"
  assert_output --partial "$t/fresh-shipped.py:1: reads status and pr|merged together"
  refute_output --partial "ok.rs"
  refute_output --partial "note.rs"
  refute_output --partial "subset.rs"
  refute_output --partial "pair.rs"
  refute_output --partial "branch.rs"
  refute_output --partial "no-compare"
  refute_output --partial "columns.rs"
  refute_output --partial "blob.rs"
}

@test "negative controls for debt: a copy not listed, a stale entry, a missing file, a count above the pin and one below it all fail" {
  local t="$BATS_TEST_TMPDIR" n
  n=$(DOTFILES_PRIVATE="$PRIVATE" "$REPO_ROOT/.local/bin/fact-owners" count --debt)
  # a pin above the count, as a debt entry dropped without lowering the pin leaves it (no real entry: debt reaches 0)
  sed "s/\"debt_pinned\": [0-9]*/\"debt_pinned\": $((n + 1))/" "$OWNERS" > "$t/dropped.json"
  run FACT_OWNERS check --owners "$t/dropped.json" --debt
  assert_failure
  assert_output --partial "are below debt_pinned"
  # an entry whose file holds no copy any more, one whose file is gone, and a pin under the count: the two
  # entries put the count at n + 2 over a pin left at n, which holds at a debt of 0, where n - 1 is no pin
  sed -e '/"fact": "`room-verdict`/,/^    }/ s/"debt": "-"/"debt": "`.local\/bin\/fact-owners` (ar-6967)"/' \
    -e '/"fact": "One shepherd pass/,/^    }/ s/"debt": "-"/"debt": "`.local\/bin\/no-such-file` (ar-6967)"/' "$OWNERS" > "$t/bad.json"
  run FACT_OWNERS check --owners "$t/bad.json" --debt
  assert_failure
  assert_output --partial "debt .local/bin/fact-owners (ar-6967) is no longer a copy"
  assert_output --partial "debt .local/bin/no-such-file does not exist"
  assert_output --partial "are above debt_pinned $n"
  # a copy of the account list in a file no Debt cell lists
  mkdir -p "$t/hub-core/src"
  printf '%s\n' 'let names = ["main", "alt", "bnb"];' > "$t/hub-core/src/fresh.rs"
  run FACT_OWNERS check --owners "$OWNERS" --generated "$t/hub-core/src/fresh.rs"
  assert_failure
  assert_output --partial "accounts: a copy outside its home"
  assert_output --partial "$t/hub-core/src/fresh.rs:1: a list of 3 account words"
  # a match whose arms pick one verdict is a classifier, not a copy of the list
  printf '%s\n' 'let v = match rc {' '    1 => "FAILED",' '    75 => "BLOCKED",' '    _ if n > 0 => "WORKED",' '    _ => "NOOP",' '};' > "$t/hub-core/src/arms.rs"
  run FACT_OWNERS check --owners "$OWNERS" --generated "$t/hub-core/src/arms.rs"
  assert_success
}

@test "negative controls for schema tags and config keys: a tag with no row, a schema doc with no tag, a key the conf lacks, a reader that never reads it and a vocabulary rule that reads no words all fail" {
  local t="$BATS_TEST_TMPDIR"
  mkdir -p "$t/repo/.config/fact-owners" "$t/repo/.local/bin" "$t/repo/docs"
  cp "$REPO_ROOT/.config/fact-owners/rules.json" "$t/repo/.config/fact-owners/"
  # a copy of the repo's rules pointed at a scratch tree: a tag naming no row, then an untagged doc
  printf '%s\n' '| field | <!-- derived: no-such-row --> |' > "$t/repo/docs/schema.md"
  python3 - "$t/repo/.config/fact-owners/rules.json" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d["vocab"], d["raw"] = [{"row": "buckets", "name": "empty", "source": {"words": []}, "home": []}], []
d["schema_docs"] = ["docs/schema.md"]
d["config_keys"] = [{"conf": "conf.json", "key": "absent", "reader": ".local/bin/reader:load"},
                    {"conf": "conf.json", "key": "rung", "reader": ".local/bin/reader:load"}]
json.dump(d, open(p, "w"))
PY
  mkdir -p "$t/repo/.local/lib"; cp "$REPO_ROOT/.local/lib/rust_tests.py" "$REPO_ROOT/.local/lib/dotfiles_tree.py" "$t/repo/.local/lib/"
  cp "$REPO_ROOT/.local/bin/fact-owners" "$t/repo/.local/bin/fact-owners"
  printf '%s\n' '{"build": {"rung": "x"}}' > "$t/repo/conf.json"
  printf '%s\n' 'load() {' '  :' '}' > "$t/repo/.local/bin/reader"
  run env DOTFILES_PRIVATE="$PRIVATE" "$t/repo/.local/bin/fact-owners" check --owners "$OWNERS" --generated "$t/repo/.local/bin/reader"
  assert_failure
  assert_output --partial "tagged derived: no-such-row with no Owners row"
  assert_output --partial "rule empty: its source {\"words\": []} yields no words"
  assert_output --partial "config key absent: not in conf.json"
  assert_output --partial "its reader .local/bin/reader:load never reads it"
  printf '%s\n' 'no tag here' > "$t/repo/docs/schema.md"
  run env DOTFILES_PRIVATE="$PRIVATE" "$t/repo/.local/bin/fact-owners" check --owners "$OWNERS" --generated "$t/repo/.local/bin/reader"
  assert_output --partial "a schema doc with no \`<!-- derived: <row> -->\` tag"
}

@test "negative controls for the row-id, item-active, size-tag and priority rows: a fresh copy of each is found" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' "  id=\"\$(grep -o 'id:[a-z0-9]*-[0-9]*' <<<\"\$out\")\"" > "$t/marker"
  printf '%s\n' "  jq 'select(.state == \"queued\" or .state == \"running\" or .state == \"review\")'" > "$t/active"
  printf '%s\n' '  [[ "$text" == *"#size/"* ]] || text+=" #size/s"' > "$t/size"
  printf '%s\n' '  case "$p" in urgent) echo 0 ;; high) echo 1 ;; low) echo 3 ;; esac' > "$t/prio"
  run check_owner_copies "$OWNERS" "$t/marker" "$t/active" "$t/size" "$t/prio"
  assert_failure
  for f in marker active size prio; do assert_output --partial "$t/$f:1:"; done
}

@test "iso-time: a hand-built offset sum and a UTC-only parse are found; a JQ_EPOCH reader is not" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' '    | (.d + "Z" | fromdateiso8601) - (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60)' > "$t/sum"
  printf '%s\n' '  - (($o[0:1] + "1") | tonumber) * (($o[1:3] | tonumber)*3600 + ($o[4:6] | tonumber) * 60)' > "$t/tight"
  printf '%s\n' '    def epoch: (sub("\\.[0-9]+"; "") | sub("\\+00:00$"; "Z") | fromdateiso8601);' > "$t/utc"
  printf '%s\n' '  jq -r --argjson since "$s" "$JQ_EPOCH"'"'"'select((.at | epoch) >= $since)'"'"'' > "$t/reader"
  run check_owner_copies "$OWNERS" "$REPO_ROOT/.local/lib/fmt.sh" "$t/sum" "$t/tight" "$t/utc" "$t/reader"
  assert_failure
  for f in sum tight utc; do assert_output --partial "$t/$f:1:"; done
  refute_output --partial "$t/reader"
  refute_output --partial "fmt.sh:"
}

@test "number-formatters: a formatter written again and a hand-built plural either way round are found, a test helper is not" {
  local t="$BATS_TEST_TMPDIR"
  printf '%s\n' 'pub fn usd_opt(c: Option<f64>) -> String { String::new() }' > "$t/a.rs"
  printf '%s\n' 'let s = if n == 1 { "" } else { "s" };' > "$t/b.rs"
  printf '%s\n' 'let s = if n != 1 { "s" } else { "" };' > "$t/c.rs"
  printf '%s\n' 'fn live() {}' '#[cfg(test)]' 'mod tests {' '    fn age(secs: f64) -> u8 { 0 }' '}' > "$t/d.rs"
  printf '%s\n' 'pub fn span(d: i64) -> String { format!("{}d", d / 86_400) }' > "$t/e.rs"
  run check_owner_copies "$OWNERS" "$t/a.rs" "$t/b.rs" "$t/c.rs" "$t/d.rs" "$t/e.rs"
  assert_failure
  assert_output --partial "$t/e.rs:1:"
  assert_output --partial "$t/a.rs:1:"
  assert_output --partial "$t/b.rs:1:"
  assert_output --partial "$t/c.rs:1:"
  refute_output --partial "$t/d.rs"
}

@test "fact-owners names lists each row key and writer file, a private writer by its path, and each registry store, for a plan's Owners: line" {
  cat > "$BATS_TEST_TMPDIR/owners.json" <<'JSON'
{"debt_pinned": 0, "rows": [
  {"fact": "`kinds`: a row kind", "writer": "`.local/bin/a:fn`", "home": "`h`", "copy": "`x`", "lock": "-", "pinned": "`t`", "debt": "-"},
  {"fact": "plain fact", "writer": "`private:.local/bin/b:fn`", "home": "`h`", "copy": "`y`", "lock": "-", "pinned": "`t`", "debt": "-"}
]}
JSON
  echo '{"stores":{"holds":{"writer":".local/bin/agent-hold"}}}' > "$BATS_TEST_TMPDIR/stores.json"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/stores.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/owners.json"
  assert_success
  assert_output $'.local/bin/a\n.local/bin/b\nholds\nkinds'
  # an unreadable registry leaves the rows' names standing
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/none.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/owners.json"
  assert_success
  assert_output $'.local/bin/a\n.local/bin/b\nkinds'
  # a registry that is there but broken is named, never read as no stores
  echo '{"stores":[' > "$BATS_TEST_TMPDIR/bad.json"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/bad.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/owners.json"
  assert_failure
  assert_output --partial "cannot read the store registry $BATS_TEST_TMPDIR/bad.json"
  echo '{"stores":[{"holds":1}]}' > "$BATS_TEST_TMPDIR/bad.json"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/bad.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/owners.json"
  assert_failure
  assert_output --partial "stores is not an object"
  # a broken Owners file is named and fails, never read as no rows: the plan check refuses on it
  echo '{"debt_pinned": 0, "rows": [' > "$BATS_TEST_TMPDIR/broken.json"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/stores.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/broken.json"
  assert_failure
  assert_output --partial "cannot read the Owners file $BATS_TEST_TMPDIR/broken.json"
  echo '{"debt_pinned": 0, "rows": [{"fact": "f", "writer": "w"}]}' > "$BATS_TEST_TMPDIR/broken.json"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/stores.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/broken.json"
  assert_failure
  assert_output --partial "row 0 is not an object of the string fields"
  AGENT_STORES_REGISTRY="$BATS_TEST_TMPDIR/stores.json" run FACT_OWNERS names --owners "$BATS_TEST_TMPDIR/absent.json"
  assert_failure
  assert_output --partial "cannot read the Owners file"
}

@test "fact-owners count prints rows=N beside unowned, so zero unowned never reads as the whole project; --json keeps its two keys" {
  cat > "$BATS_TEST_TMPDIR/owners.json" <<'JSON'
{"debt_pinned": 0, "rows": [
  {"fact": "`kinds`: a row kind", "writer": "`.local/bin/a:fn`", "home": "`h`", "copy": "`zz-no-such-copy-a`", "lock": "-", "pinned": "`t`", "debt": "-"},
  {"fact": "plain fact", "writer": "`.local/bin/b:fn`", "home": "`h`", "copy": "`zz-no-such-copy-b`", "lock": "-", "pinned": "`t`", "debt": "-"}
]}
JSON
  : > "$BATS_TEST_TMPDIR/empty.sh"
  run FACT_OWNERS count --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_success
  assert_output 'rows=2 owner_debt=0 unowned=0'
  run FACT_OWNERS count --json --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_output '{"owner_debt": 0, "unowned": 0}'
  run FACT_OWNERS count --debt --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_output '0'
  run FACT_OWNERS count --unowned --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_output '0'
}

@test "fact-owners count --debt never starts the copy scan: no grep or xargs runs, so the rules measure stays inside its timeout" {
  cat > "$BATS_TEST_TMPDIR/owners.json" <<'JSON'
{"debt_pinned": 0, "rows": [{"fact": "plain fact", "writer": "`.local/bin/b:fn`", "home": "`h`", "copy": "`zz-no-such-copy-b`", "lock": "-", "pinned": "`t`", "debt": "-"}]}
JSON
  : > "$BATS_TEST_TMPDIR/empty.sh"
  mkdir "$BATS_TEST_TMPDIR/shim"
  for t in grep xargs; do
    printf '#!/bin/sh\necho %s >> "%s/scan.log"\nexec /usr/bin/%s "$@"\n' "$t" "$BATS_TEST_TMPDIR" "$t" > "$BATS_TEST_TMPDIR/shim/$t"
    chmod +x "$BATS_TEST_TMPDIR/shim/$t"
  done
  PATH="$BATS_TEST_TMPDIR/shim:$PATH" run FACT_OWNERS count --debt --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_output '0'
  [ ! -e "$BATS_TEST_TMPDIR/scan.log" ]
  PATH="$BATS_TEST_TMPDIR/shim:$PATH" run FACT_OWNERS count --unowned --owners "$BATS_TEST_TMPDIR/owners.json" "$BATS_TEST_TMPDIR/empty.sh"
  assert_output '0'
  [ -e "$BATS_TEST_TMPDIR/scan.log" ]
}
