#!/usr/bin/env bats
# review-findings: the findings record of /code-review and kb-reviewer (~/.local/src/docs/judges.md,
# review-fixed). The fixture is a throwaway git repo with a GitHub origin and a canned transcript.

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
  git -C "$REPO" remote add origin https://github.com/o/r.git
  seq 1 20 | sed 's/^/line /' > "$REPO/a.sh"
  git -C "$REPO" add a.sh
  git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm init
  HEAD_SHA="$(git -C "$REPO" rev-parse HEAD)"
  # schedules-sync prs, canned: PR 42's head is the fixture's commit.
  printf '#!/usr/bin/env bash\necho %s\n' "'[{\"number\":42,\"head_sha\":\"$HEAD_SHA\"}]'" > "$SANDBOX/bin/schedules-sync"
  chmod +x "$SANDBOX/bin/schedules-sync"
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
  want="$(sed -n '7,13p' "$REPO/a.sh" | head -c -1 | sha1sum | cut -c1-16)"
  assert_equal "$(jq -r 'select(.kind == "finding") | .ctx' "$REVIEW_FINDINGS")" "$want"
}

@test "hook: a review with no findings still records its review line, which recall needs" {
  transcript "high"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload '[]')'"
  run -0 jq -c '[.kind, .findings]' "$REVIEW_FINDINGS"
  assert_output '["review",0]'
}

@test "hook: a PR number in the review command is its target, read at the PR store's head" {
  transcript "high --max-findings 5 42"
  echo 'line 10 changed in the tree' > "$REPO/a.sh"
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  run -0 jq -c 'select(.kind == "finding") | [.pr, .branch, .head == "'"$HEAD_SHA"'", .ctx_n]' "$REVIEW_FINDINGS"
  assert_output '[42,"",true,7]'
  # The hash is of the committed lines 7..13, not the working tree's one line.
  want="$(git -C "$REPO" show HEAD:a.sh | sed -n '7,13p' | head -c -1 | sha1sum | cut -c1-16)"
  assert_equal "$(jq -r 'select(.kind == "finding") | .ctx' "$REVIEW_FINDINGS")" "$want"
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
  yes '{"type":"user","message":{"role":"user","content":"filler turn, nothing to see"}}' | head -n 22000 >> "$HOME/t.jsonl"
  jq -cn '{type: "assistant", message: {role: "assistant", content: [{type: "tool_use", id: "r9", name: "ReportFindings", input: {}}]}}' >> "$HOME/t.jsonl"
  # No tool_use_id in the payload: the newest ReportFindings call is this one, not an earlier review's.
  run -0 bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  assert_equal "$(jq -c 'select(.kind == "review") | [.reviewer, .level, .pr]' "$REVIEW_FINDINGS")" '["code-review","high",42]'
}

@test "hook: a PR store that cannot be read still records the review, with no neighbourhood" {
  rm "$SANDBOX/bin/schedules-sync"
  transcript "high 42"
  run -0 env PATH="$SANDBOX/bin:/usr/bin:/bin" bash -c "$(printf '%q' "$RF") record --hook <<<'$(payload "$FINDING")'"
  run -0 jq -c '[.kind, .pr, .head, .ctx_n]' "$REVIEW_FINDINGS"
  assert_line --index 0 '["review",42,"",null]'
  assert_line --index 1 '["finding",42,"",0]'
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
  run -0 bash -c "$(printf '%q' "$RF") record --reviewer kb-reviewer --pr 7 <<<'{\"findings\":[{\"file\":\"a.sh\",\"line\":\"1\",\"severity\":\"BLOCK\"},{\"file\":\"a.sh\",\"severity\":\"NIT\"},{\"file\":\"a.sh\",\"line\":1e999}]}'"
  run -0 jq -c '[.kind, .reviewer, .pr, .line, .ctx_n]' "$REVIEW_FINDINGS"
  assert_line --index 0 '["review","kb-reviewer",7,null,null]'
  # Line 1 has no lines above it: its neighbourhood is lines 1..4.
  assert_line --index 1 '["finding","kb-reviewer",7,1,4]'
  assert_line --index 2 '["finding","kb-reviewer",7,null,0]'
  # A line JSON reads as infinity is no line.
  assert_line --index 3 '["finding","kb-reviewer",7,null,0]'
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
