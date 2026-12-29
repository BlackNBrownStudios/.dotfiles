#!/usr/bin/env bats
# session-preflight.sh on UserPromptSubmit: the first prompt of a session gets the project's lessons
# that match it (a dispatched session's: its item title), less the ones turn 1 already carried,
# logged as delivered, and up to 2 hub pages it matches; a later prompt and a prompt nothing matches get nothing.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  ln -s "$REPO_ROOT/.local/bin/lessons" "$SANDBOX/bin/lessons"
  mkdir -p "$HOME/.config/shared-hooks" "$HOME/.agent/lessons" "$SANDBOX/run"
  DEPLOY="$SANDBOX/deploy"; mkdir -p "$DEPLOY"
  cp "$REPO_ROOT/.config/shared-hooks/"{session-preflight.sh,stop-session-changes.py} "$DEPLOY/"
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$DEPLOY/"
  HOOK="$DEPLOY/session-preflight.sh"
  export XDG_RUNTIME_DIR="$SANDBOX/run"
  REPO="$SANDBOX/repo"; mkdir -p "$REPO"
  # The preflight's project dir decides the lessons file, not the payload cwd (another dir here).
  export CLAUDE_PROJECT_DIR="$REPO"
  L="$HOME/.agent/lessons/repo.md"
  cat > "$L" <<'EOF'
# repo lessons

- 2026-10-01: **Waybar chips cost width.** A new waybar chip costs about 54 px of the bar.
- 2026-10-02: **A waybar chip needs a click target.** The chip width sets it.
- 2026-10-03: **Nightly reds need one owner.** Nobody owns the nightly test run.
EOF
}

prompt() { # SID PROMPT
  jq -nc --arg s "$1" --arg p "$2" --arg c "$SANDBOX" \
    '{hook_event_name: "UserPromptSubmit", session_id: $s, prompt: $p, cwd: $c}' | bash "$HOOK"
}

@test "the first prompt gets its matched lessons, logged; the second prompt gets nothing" {
  run prompt s1 "make the waybar chip width smaller"
  assert_success
  ctx=$(jq -r .hookSpecificOutput.additionalContext <<<"$output")
  assert_equal "$(jq -r .hookSpecificOutput.hookEventName <<<"$output")" UserPromptSubmit
  [[ "$ctx" == "## Lessons for this work (2 matched on the first prompt)"$'\n'* ]] || fail "header: $ctx"
  [[ "$ctx" == *"Waybar chips cost width"* && "$ctx" == *"click target"* ]] || fail "lessons: $ctx"
  [[ "$ctx" != *"Nightly reds"* ]] || fail "a lesson nothing matched: $ctx"
  run cat "$HOME/.agent/lessons/_delivered/$(date +%Y-%m).tsv"
  assert_output --regexp "^$(date +%F)	repo	[0-9a-f]{8},[0-9a-f]{8}$"
  run prompt s1 "make the waybar chip width smaller"
  assert_success
  assert_output ""
}

@test "a first prompt nothing matches adds nothing and still counts; one under three words does not count" {
  run prompt s2 "continue"
  assert_output ""
  [ ! -e "$SANDBOX/run/lessons-shown/s2.done" ]
  run prompt s2 "set up the kubernetes ingress"
  assert_success
  assert_output ""
  [ -e "$SANDBOX/run/lessons-shown/s2.done" ]
  run prompt s2 "make the waybar chip width smaller"
  assert_output ""
}

@test "what the preflight showed is left out and the count says what is left; all of it shown adds nothing" {
  # What turn 1 carried, as the SessionStart branch records it for the first prompt.
  mkdir -p "$SANDBOX/run/lessons-shown"
  lessons pick --matched "$L" "waybar chip click target" | grep 'click target' > "$SANDBOX/run/lessons-shown/s3"
  run prompt s3 "make the waybar chip width smaller"
  ctx=$(jq -r .hookSpecificOutput.additionalContext <<<"$output")
  [[ "$ctx" == "## Lessons for this work (1 matched on the first prompt)"$'\n'* ]] || fail "header: $ctx"
  [[ "$ctx" == *"Waybar chips cost width"* && "$ctx" != *"click target"* ]] || fail "lessons: $ctx"
  [ ! -e "$SANDBOX/run/lessons-shown/s3" ] || fail "the shown file outlived the first prompt"
  lessons pick --matched "$L" "waybar chip width" > "$SANDBOX/run/lessons-shown/s4"
  run prompt s4 "make the waybar chip width smaller"
  assert_output ""
}

@test "the preflight records its lessons for the session, and nothing once the first prompt is past" {
  git -C "$REPO" init -q .
  # The preflight hands out only the lessons that match the work, which for a dispatched session is its item's title.
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && echo %s\n' \
    "'{\"title\":\"x P2: waybar chip click target\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  export AGENT_QUEUE_ITEM=x-p2
  bash "$HOOK" <<<'{"source":"startup","session_id":"s5"}' >/dev/null
  run cat "$SANDBOX/run/lessons-shown/s5"
  assert_success
  assert_line --index 0 --partial "## Lessons"
  prompt s5 "set up the kubernetes ingress" >/dev/null
  bash "$HOOK" <<<'{"source":"resume","session_id":"s5"}' >/dev/null
  [ ! -e "$SANDBOX/run/lessons-shown/s5" ] || fail "a resume after the first prompt left a file"
}

@test "a dispatched session's first prompt matches its item title, not its brief" {
  git -C "$REPO" init -q .
  # The queue answers once $SANDBOX/up exists, so a test can make the startup lookup miss.
  printf '#!/usr/bin/env bash\n[ -e %q ] && [ "$1" = show ] && echo %s\n' "$SANDBOX/up" \
    "'{\"title\":\"x P2: waybar chip click target\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  export AGENT_QUEUE_ITEM=x-p2
  # The brief's words match the nightly lesson; the item title does not.
  brief="Phase 2 of the plan /home/x/nightly.md: give the nightly test run one owner, then fix it"
  # Startup got the title: what it matched is left out, and the brief adds nothing.
  touch "$SANDBOX/up"
  bash "$HOOK" <<<'{"source":"startup","session_id":"s9"}' >/dev/null
  run cat "$SANDBOX/run/lessons-shown/s9"
  [[ "$output" == *"click target"* ]] || fail "startup matched the title: $output"
  run prompt s9 "$brief"
  assert_success
  assert_output ""
  # Startup's lookup missed, and so did the first prompt's: that prompt adds nothing and the next
  # one tries again, with the title's lessons and still none from the brief.
  rm "$SANDBOX/up"
  bash "$HOOK" <<<'{"source":"startup","session_id":"s10"}' >/dev/null
  [ ! -e "$SANDBOX/run/lessons-shown/s10" ] || fail "a missed lookup recorded lessons"
  run prompt s10 "$brief"
  assert_success
  assert_output ""
  [ ! -e "$SANDBOX/run/lessons-shown/s10.done" ] || fail "a missed lookup spent the first prompt"
  touch "$SANDBOX/up"
  run prompt s10 "$brief"
  assert_success
  ctx=$(jq -r .hookSpecificOutput.additionalContext <<<"$output")
  [[ "$ctx" == "## Lessons for this work ("*" matched on its queue item's title)"$'\n'* ]] || fail "header: $ctx"
  [[ "$ctx" == *"click target"* && "$ctx" != *"Nightly reds"* ]] || fail "lessons: $ctx"
  # An item that never resolves gets one retry, then the prompt is spent with no lessons.
  rm "$SANDBOX/up"
  run prompt s11 "$brief"
  assert_output ""
  run prompt s11 "$brief"
  assert_output ""
  [ -e "$SANDBOX/run/lessons-shown/s11.done" ] || fail "the retry never ended"
}

@test "a prompt far past the argument size limit is cut, not dropped" {
  { printf 'make the waybar chip width smaller '; head -c 300000 /dev/zero | tr '\0' x; } > "$SANDBOX/big"
  run bash -c 'jq -nc --rawfile p "$1" "{hook_event_name: \"UserPromptSubmit\", session_id: \"s6\", prompt: \$p}" | bash "$2"' _ "$SANDBOX/big" "$HOOK"
  assert_success
  [[ "$(jq -r .hookSpecificOutput.additionalContext <<<"$output")" == *"Waybar chips cost width"* ]] || fail "$output"
}

@test "a session id that is not a plain token writes nothing" {
  run prompt "../x" "make the waybar chip width smaller"
  assert_output ""
  git -C "$REPO" init -q .
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && echo %s\n' \
    "'{\"title\":\"x P2: waybar chip click target\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  AGENT_QUEUE_ITEM=x-p2 bash "$HOOK" <<<'{"source":"startup","session_id":"../x"}' >/dev/null
  [ ! -e "$SANDBOX/x" ] && [ ! -e "$SANDBOX/run/x" ]
  [ -z "$(ls -A "$SANDBOX/run/lessons-shown" 2>/dev/null)" ] || fail "an unsafe id wrote: $(ls "$SANDBOX/run/lessons-shown")"
}

@test "the first prompt also gets the plans whose titles match it; none match, no section" {
  ln -s "$REPO_ROOT/.local/bin/sessions" "$SANDBOX/bin/sessions"
  mkdir -p "$HOME/.agent/plans/_live"
  printf '# Agent-runtime board ledger, then cut it to reds\n\n## Phases\n\n- [ ] cut\n' \
    > "$HOME/.agent/plans/_live/pasted-content-id-d99b-delightful-leaf.md"
  run prompt s7 "did we finish the agent-runtime board ledger cut"
  assert_success
  ctx=$(jq -r .hookSpecificOutput.additionalContext <<<"$output")
  [[ "$ctx" == "## Plans whose titles match the first prompt"* ]] || fail "header: $ctx"
  [[ "$ctx" == *"- Agent-runtime board ledger, then cut it to reds ("*"phases 0/1"*"pasted-content-id-d99b-delightful-leaf.md"* ]] || fail "plan: $ctx"
  run prompt s8 "set up the kubernetes ingress"
  assert_output ""
  # A dispatched session's first prompt is its brief, which names its own plan: no plans section.
  AGENT_QUEUE_ITEM=x-p2 run prompt s9 "did we finish the agent-runtime board ledger cut"
  assert_success
  assert_output ""
}

# hub_fixture: the hint's conf beside the hook and a kblab that answers `knowledge search` with
# $SANDBOX/search.json (the arguments after `search` appended to $SANDBOX/queries) and `knowledge list <d>`
# with $SANDBOX/list.json; a $SANDBOX/fail file makes search fail, a $SANDBOX/listfail one list.
hub_fixture() {
  cp "$REPO_ROOT/.config/shared-hooks/knowledge-hint.conf" "$DEPLOY/"
  cat > "$SANDBOX/bin/kblab" <<STUB
#!/usr/bin/env bash
case "\$2" in
  search) [ ! -e "$SANDBOX/fail" ] || exit 1; printf '%s\n' "\${*:3}" >> "$SANDBOX/queries"; cat "$SANDBOX/search.json" ;;
  list) [ ! -e "$SANDBOX/listfail" ] || exit 1; cat "$SANDBOX/list.json" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/kblab"
  # The core page twice (two of its sections), a core page under the cut-off, the session's own project
  # page, another project's and a health page, both scored high.
  cat > "$SANDBOX/search.json" <<'JSON'
[{"name":"core/ops/ci","score":30.1},{"name":"core/ops/ci","score":22},
 {"name":"projects/other/secret","score":29},{"name":"subjects/health/sleep","score":28},
 {"name":"projects/repo/release","score":21},{"name":"core/ops/deploys","score":14.9}]
JSON
  printf '[{"name":"core/ops/ci","summary":"How CI runs\\nand fails"},{"name":"projects/repo/release","summary":"%s"}]\n' \
    "$(printf 'word %.0s' $(seq 60))" > "$SANDBOX/list.json"
}

hint_lines() { jq -r .hookSpecificOutput.additionalContext <<<"$1" | grep '^Hub page for this work: ' || true; }

@test "the first prompt names up to 2 hub pages over the cut-off, core and its own project's only, with their summaries" {
  hub_fixture
  run prompt h1 "why is ci red on the waybar chip width $(seq -s ' ' 1 30)"
  assert_success
  ctx=$(jq -r .hookSpecificOutput.additionalContext <<<"$output")
  [[ "$ctx" == "## Lessons for this work"* ]] || fail "the lessons lead: $ctx"
  run hint_lines "$output"
  assert_line --index 0 'Hub page for this work: `kblab knowledge show core/ops/ci`: How CI runs and fails'
  assert_line --index 1 --regexp '^Hub page for this work: `kblab knowledge show projects/repo/release`: (word ){39}word\.\.\.$'
  [ "${#lines[@]}" = 2 ] || fail "more than 2 pages: $output"
  [[ "$output" != *other/secret* && "$output" != *health* && "$output" != *deploys* ]] || fail "a page that never shows: $output"
  # The query is the prompt's first 12 distinct words, after `--`.
  run cat "$SANDBOX/queries"
  assert_output -- "--json -n 20 -- why is ci red on the waybar chip width 1 2 3"
}

@test "a prompt that starts with a dash is a query, a conf with no final newline reads whole, a page with no summary is still named" {
  hub_fixture
  printf '%s' "$(cat "$DEPLOY/knowledge-hint.conf")" > "$DEPLOY/knowledge-hint.conf"
  touch "$SANDBOX/listfail"
  run --separate-stderr prompt h7 "- fix the flaky check on main"
  assert_success
  run hint_lines "$output"
  assert_line --index 0 'Hub page for this work: `kblab knowledge show core/ops/ci`'
  assert_line --index 1 'Hub page for this work: `kblab knowledge show projects/repo/release`'
  run cat "$SANDBOX/queries"
  assert_output -- "--json -n 20 -- - fix the flaky check on main"
}

@test "no page over the cut-off, a failed search and no conf add no hub page; a canary item gets none" {
  hub_fixture
  echo '[{"name":"core/ops/ci","score":15}]' > "$SANDBOX/search.json"
  run prompt h2 "set up the kubernetes ingress"
  assert_success
  assert_output ""
  touch "$SANDBOX/fail"
  run --separate-stderr prompt h3 "set up the kubernetes ingress"
  assert_success
  assert_output ""
  [[ "$stderr" == *"kblab knowledge search failed"*"so no hub page is named"* ]] || fail "the miss is not said: $stderr"
  rm "$SANDBOX/fail"
  hub_fixture
  rm "$DEPLOY/knowledge-hint.conf"
  run prompt h4 "set up the kubernetes ingress"
  assert_output ""
  # A canary's full-condition run keeps the context the ablation scored, so it is shown no page.
  rm -f "$SANDBOX/queries"
  cp "$REPO_ROOT/.config/shared-hooks/knowledge-hint.conf" "$DEPLOY/"
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && echo %s\n' "'{\"title\":\"check(canary): kubernetes ingress 2026w53\",\"from\":\"canary\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  AGENT_QUEUE_ITEM=canary-ci run prompt h5 "Phase 1 of the canary brief, run it"
  assert_success
  assert_output ""
  [ ! -e "$SANDBOX/queries" ] || fail "searched: $(cat "$SANDBOX/queries")"
  # The same item as real work is searched on its title.
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && echo %s\n' "'{\"title\":\"x P2: fix the ci red\"}'" > "$SANDBOX/bin/agent-queue"
  echo '[{"name":"core/ops/ci","score":16}]' > "$SANDBOX/search.json"
  AGENT_QUEUE_ITEM=x-p2 run prompt h6 "Phase 2 of the plan /home/x/ci.md: do it"
  run hint_lines "$output"
  assert_output 'Hub page for this work: `kblab knowledge show core/ops/ci`: How CI runs and fails'
  run cat "$SANDBOX/queries"
  assert_output -- "--json -n 20 -- fix the ci red"
}
