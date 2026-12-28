#!/usr/bin/env bats
# review-findings: the findings record of /code-review and kb-reviewer (~/.local/src/docs/judges.md,
# review-fixed). The fixture is a throwaway git repo whose origin, a bare repo at o/r.git, holds
# PR 42's head as refs/pull/42/head, and a canned transcript.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  RF="$REPO_ROOT/.local/bin/review-findings"
  export REVIEW_FINDINGS="$HOME/findings.jsonl"
  REPO="$HOME/repo"
  git init -q -b main "$REPO"
  git init -q --bare "$HOME/o/r.git"
  git -C "$REPO" remote add origin "$HOME/o/r.git"
  seq 1 20 | sed 's/^/line /' > "$REPO/a.sh"
  git -C "$REPO" add a.sh
  git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm init
  HEAD_SHA="$(git -C "$REPO" rev-parse HEAD)"
  git -C "$REPO" push -q origin HEAD:refs/pull/42/head
}

# transcript <command args>: a transcript whose newest review command is /code-review <args>
transcript() {
  jq -cn --arg a "$1" '{type: "user", message: {role: "user",
    content: "<command-message>code-review</command-message>\n<command-name>/code-review</command-name>\n<command-args>\($a)</command-args>"}}' > "$HOME/t.jsonl"
}

# payload <findings json>: the PostToolUse payload of a ReportFindings call in the fixture repo
payload() {
  jq -cn --arg c "$REPO" --arg t "$HOME/t.jsonl" --argjson f "$1" \
    '{hook_event_name: "PostToolUse", tool_name: "ReportFindings", cwd: $c, transcript_path: $t, tool_input: {findings: $f}}'
}

FINDING='[{"file":"a.sh","line":10,"category":"correctness","severity":"important","short_summary":"off by one","summary":"the loop stops one short"}]'

@test "hook: one review line and one line per finding, keyed by repo, branch, head and the neighbourhood" {
  transcript "high"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(wc -l < "$REVIEW_FINDINGS")" 2
  run -0 jq -c 'select(.kind == "review") | [.reviewer, .repo, .branch, .head == "'"$HEAD_SHA"'", .level, .findings]' "$REVIEW_FINDINGS"
  assert_output '["code-review","o/r","main",true,"high",1]'
  run -0 jq -c 'select(.kind == "finding") | [.file, .line, .category, .severity, .summary, .ctx_n, (.ctx | length)]' "$REVIEW_FINDINGS"
  assert_output '["a.sh",10,"correctness","important","the loop stops one short",7,16]'
  # The hash is of lines 7..13 with trailing space dropped, as label reads a later version.
  want="$(printf '%s' "$(sed -n '7,13p' "$REPO/a.sh")" | sha1sum | cut -c1-16)"
  assert_equal "$(jq -r 'select(.kind == "finding") | .ctx' "$REVIEW_FINDINGS")" "$want"
}

@test "hook: a review with no findings still records its review line, which recall needs" {
  transcript "high"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload '[]')'"
  run -0 jq -c '[.kind, .findings]' "$REVIEW_FINDINGS"
  assert_output '["review",0]'
}

@test "hook: a PR number or this repo's PR URL is the target, read at the PR's head on the remote now" {
  # A push since: the PR's head is a commit this checkout's HEAD and tree are not.
  git -C "$REPO" checkout -qb pr
  sed -i 's/^line 10$/line 10 fixed/' "$REPO/a.sh"
  git -C "$REPO" -c user.name=t -c user.email=t@t commit -qam push
  PR_SHA="$(git -C "$REPO" rev-parse HEAD)"
  git -C "$REPO" push -q origin HEAD:refs/pull/42/head
  git -C "$REPO" checkout -q main
  echo 'line 10 changed in the tree' > "$REPO/a.sh"
  want="$(printf '%s' "$(git -C "$REPO" show "$PR_SHA:a.sh" | sed -n '7,13p')" | sha1sum | cut -c1-16)"
  for args in "high --max-findings 5 42" "high https://github.com/o/r/pull/42"; do
    : > "$REVIEW_FINDINGS"
    transcript "$args"
    run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
    run -0 jq -c 'select(.kind == "finding") | [.repo, .pr, .branch, .head == "'"$PR_SHA"'", .ctx_n]' "$REVIEW_FINDINGS"
    assert_output '["o/r",42,"",true,7]'
    # The hash is of the PR head's lines 7..13, not HEAD's or the working tree's.
    assert_equal "$(jq -r 'select(.kind == "finding") | .ctx' "$REVIEW_FINDINGS")" "$want"
  done
}

@test "hook: another repo's PR URL, or this owner/repo on another forge, is recorded under it with no head and no neighbourhood" {
  for args in "high https://github.com/x/y/pull/42" "high https://git.example.org/o/r/pulls/42"; do
    : > "$REVIEW_FINDINGS"
    transcript "$args"
    run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
    run -0 jq -c '[.kind, .pr, .root, .head, .ctx_n]' "$REVIEW_FINDINGS"
    assert_line --index 0 '["review",42,"","",null]'
    assert_line --index 1 '["finding",42,"","",0]'
  done
  assert_equal "$(jq -r 'select(.kind == "review") | .repo' "$REVIEW_FINDINGS")" "o/r"
  # A path that looks like one, with no scheme, is no PR.
  : > "$REVIEW_FINDINGS"
  transcript "high docs/pull/7"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(jq -c 'select(.kind == "finding") | [.pr, .repo, .ctx_n]' "$REVIEW_FINDINGS")" '[null,"o/r",7]'
}

@test "hook: a stack-review Skill call between the review command and its report is not the reviewer" {
  transcript "high 42"
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "s2", name: "Skill",
    input: {skill: "stack-review", args: "low"}}]}}' >> "$HOME/t.jsonl"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr]' "$REVIEW_FINDINGS")" '["code-review","high",42]'
  # Another review that reported after the last code-review report is that reviewer, not code-review.
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "r1", name: "ReportFindings", input: {}},
    {type: "tool_use", id: "s3", name: "Skill", input: {skill: "security-review", args: "high"}}]}}' >> "$HOME/t.jsonl"
  : > "$REVIEW_FINDINGS"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING" | jq -c '. + {tool_use_id: "r2"}')'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr]' "$REVIEW_FINDINGS")" '["security-review","high",null]'
}

# rf_py <python>: run python with the script loaded as module m, under a timeout so a hang fails.
rf_py() {
  timeout 20 python3 - "$RF" <<PY
import importlib.machinery, importlib.util, io, json, os, sys, time
loader = importlib.machinery.SourceFileLoader("rf", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("rf", loader))
loader.exec_module(m)
$1
PY
}

@test "deadline: past it no call runs, and a call whose grandchild holds the pipe is killed at its timeout" {
  run -0 rf_py '
m._DEADLINE = time.monotonic() + 60
assert m.out("echo", "x") == "x", "before the deadline a call runs"
m._DEADLINE = time.monotonic()
assert m.out("echo", "x") == "" and m.git_show(".", "HEAD", "a") is None, "past it none does"
# A hung remote: the child waits on a grandchild that never ends and holds stdout, as git does on ssh.
m._DEADLINE = time.monotonic() + 1
t = time.monotonic()
assert m.bounded(["sh", "-c", "tail -f /dev/null & wait"]) is None
assert time.monotonic() - t < 5, "killed at the deadline"'
}

@test "deadline: a transcript scan past SCAN_S records the review with no target and no neighbourhood" {
  transcript "high 42"
  run -0 rf_py "
m.SCAN_S = -1
sys.stdin = io.StringIO(json.dumps($(payload "$FINDING")))
m.cmd_record(['--hook'])"
  run -0 jq -c '[.kind, .reviewer, .pr, .head, .ctx_n]' "$REVIEW_FINDINGS"
  assert_line --index 0 '["review","code-review",null,"",null]'
  assert_line --index 1 '["finding","code-review",null,"",0]'
}

@test "hook: a review run through the Skill tool is found, and one before an earlier ReportFindings call is not" {
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "s1", name: "Skill",
    input: {skill: "code-review", args: "medium 42"}}]}}' > "$HOME/t.jsonl"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr]' "$REVIEW_FINDINGS")" '["code-review","medium",42]'
  # That review reported already: a later ReportFindings call with no new command is of this checkout.
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "r1", name: "ReportFindings", input: {}}]}}' >> "$HOME/t.jsonl"
  : > "$REVIEW_FINDINGS"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING" | jq -c '. + {tool_use_id: "r2"}')'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr, .branch]' "$REVIEW_FINDINGS")" '["code-review",null,null,"main"]'
}

@test "hook: a review command more than one read chunk back is still found, and a call with no id is taken as the newest" {
  transcript "high 42"
  # About 1.7 MB of turns after the command: past one CHUNK_BYTES read from the end.
  awk 'BEGIN { while (n++ < 22000) print "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"filler turn, nothing to see\"}}" }' >> "$HOME/t.jsonl"
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "r9", name: "ReportFindings", input: {}}]}}' >> "$HOME/t.jsonl"
  # No tool_use_id in the payload: the newest ReportFindings call is this one, not an earlier review's.
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr]' "$REVIEW_FINDINGS")" '["code-review","high",42]'
}

@test "hook: a PR the remote does not have still records the review, with no neighbourhood" {
  transcript "high 43"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  run -0 jq -c '[.kind, .pr, .head, .ctx_n]' "$REVIEW_FINDINGS"
  assert_line --index 0 '["review",43,"",null]'
  assert_line --index 1 '["finding",43,"",0]'
}

@test "hook: a re-report after fixes records nothing" {
  transcript "high --fix"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload '[{"file":"a.sh","line":3,"outcome":"fixed"}]')'"
  [ ! -s "$REVIEW_FINDINGS" ]
}

@test "hook: an error goes to stderr and never fails the tool call" {
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'not json'"
  assert_output --partial 'review-findings:'
  [ ! -s "$REVIEW_FINDINGS" ]
  # Outside the hook the same error fails, so a caller sees it.
  run -1 bash -c "$(printf '%q' "$RF") record --reviewer kb-reviewer <<<'not json'"
  run -1 "$RF" record --bogus
  assert_output 'review-findings: unknown argument --bogus'
}

@test "kb-reviewer: a findings list on stdin, a line given as text is read, one with no line keeps no neighbourhood" {
  cd "$REPO"
  run -0 bash -c "$(printf '%q' "$RF") record --reviewer kb-reviewer --pr 7 <<<'{\"findings\":[{\"file\":\"a.sh\",\"line\":\"1\",\"severity\":\"BLOCK\"},{\"file\":\"a.sh\",\"severity\":\"NIT\"},{\"file\":\"a.sh\",\"line\":1e999},{\"file\":\"a.sh\",\"line\":\"\u00b2\"},{\"file\":\"a.sh\",\"line\":\"$(printf '1%.0s' {1..5000})\"},{\"file\":\"../repo/a.sh\",\"line\":3},{\"file\":\"/etc/passwd\",\"line\":1},{\"file\":\"a\u0000b\",\"line\":1}]}'"
  run -0 jq -c '[.kind, .reviewer, .pr, .line, .ctx_n]' "$REVIEW_FINDINGS"
  assert_line --index 0 '["review","kb-reviewer",7,null,null]'
  # Line 1 has no lines above it: its neighbourhood is lines 1..4.
  assert_line --index 1 '["finding","kb-reviewer",7,1,4]'
  assert_line --index 2 '["finding","kb-reviewer",7,null,0]'
  # A line JSON reads as infinity is no line, and so is a non-ASCII digit, without dropping the review.
  assert_line --index 3 '["finding","kb-reviewer",7,null,0]'
  assert_line --index 4 '["finding","kb-reviewer",7,null,0]'
  # A digit string too long for int() is no line either.
  assert_line --index 5 '["finding","kb-reviewer",7,null,0]'
  # A path outside the checkout, or with a NUL, is never read.
  assert_line --index 6 '["finding","kb-reviewer",7,3,0]'
  assert_line --index 7 '["finding","kb-reviewer",7,1,0]'
  assert_line --index 8 '["finding","kb-reviewer",7,1,0]'
}

@test "lanes: a line cut short is skipped, not the record, and a reviewer name with white space is refused" {
  cd "$REPO"
  run -0 bash -c "$(printf '%q' "$RF") record --reviewer kb-reviewer <<<'[]'"
  printf '{"kind":"review","reviewer":"code-rev\n{"kind":"review","reviewer":"a b"}\n' >> "$REVIEW_FINDINGS"
  run -1 bash -c "$(printf '%q' "$RF") record --reviewer 'kb reviewer' <<<'[]'"
  assert_output --partial "reviewer name 'kb reviewer' is not"
  run -0 "$RF" lanes
  assert_output 'kb-reviewer'
}

@test "label: a PR store body that is not a list of objects is no PRs, and a failed read is no store, never a crash" {
  printf '#!/usr/bin/env bash\necho "$PR_BODY"\nexit "${PR_RC:-0}"\n' > "$SANDBOX/bin/schedules-sync"
  chmod +x "$SANDBOX/bin/schedules-sync"
  PR_BODY='{"a":1}' run -0 rf_py 'assert m.pr_store("o/r") == []'
  PR_BODY='[1, "x", {"number": 2}]' run -0 rf_py 'assert m.pr_store("o/r") == [{"number": 2}]'
  # A stale store exits 1 and still prints its rows: they count.
  PR_BODY='[{"number": 2}]' PR_RC=1 run -0 rf_py 'assert m.pr_store("o/r") == [{"number": 2}]'
  # A failed run that printed nothing, or text that is no JSON, is an unread store, never an empty one.
  PR_BODY='' PR_RC=2 run -0 rf_py 'assert m.pr_store("o/r") is None'
  PR_BODY='not json' run -0 rf_py 'assert m.pr_store("o/r") is None'
}
