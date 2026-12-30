#!/usr/bin/env bats
# plan-standard.sh: the gate reads planning.md, so these run against the real doc. It checks the
# Epic, Phases, Chain, Owners, Removes and Rejected rules only; a plan with thin or missing sections passes.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

ROOT="$BATS_TEST_DIRNAME/../.."
HOOK="$ROOT/.claude/hooks/plan-standard.sh"

setup() {
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.local/src/docs" "$HOME/.config/shared-hooks" "$HOME/.config/agentctl" "$HOME/docs"
  ln -s "$(cd "$ROOT" && pwd)/.local/src/docs/planning.md" "$HOME/.local/src/docs/planning.md"
  ln -s "$(cd "$ROOT" && pwd)/.local/src/docs/fleet-states.md" "$HOME/.local/src/docs/fleet-states.md"
  ln -s "$(cd "$ROOT" && pwd)/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/project-name.sh"
  : > "$HOME/docs/standards.md"
  cat > "$HOME/.config/shared-hooks/project-map.json" <<'JSON'
{"paths": {}, "trackers": {
  "agame": {"type": "game"}, "anapp": {"type": "app"}, "aninfra": {"type": "infra"},
  "untyped": {}, "gig": {"client": "acme"}}}
JSON
  for p in agame anapp aninfra untyped gig; do mkdir -p "$HOME/work/$p"; done
  unset PROJECT_MAP_FILE
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$BATS_TEST_TMPDIR/overrides"
}

# base -> a plan that passes the base standard.
base() {
  cat <<EOF
# A plan

## Changes

Adds: one doc row.
Removes: none: a doc row replaces nothing.
Files: no rows.
Net: +1 row.

## Context

The ask, and what done looks like.

## Approach

What we will do.

Rejected: the other way.

## Reviewed

- Existing: the readers.
- Overlap: no open rows.
- Standards: \`~/docs/standards.md\`

## Risks

Small, and reversible.

## Verification

Real surface, negative control, live when deployed.
EOF
}

# without <section> reads a plan on stdin and drops that section.
without() { awk -v h="## $1" '/^## /{skip = ($0 == h)} !skip'; }

@test "the sections table is not checked: a plan with none of them but a Removes: line passes" {
  run gate aninfra "$(printf '# A plan\n\n## Changes\n\nRemoves: none: one new doc row, nothing replaced.\n')"
  assert_output ''
  run gate agame "$(base | without Verification | without Risks)"
  assert_output ''
  run gate aninfra "$(base | sed 's/^Small, and reversible\.$/n\/a/' | sed '/Standards:/d')"
  assert_output ''
}

gate() { # gate <project> <plan>
  jq -nc --arg c "$HOME/work/$1" --arg p "$2" \
    '{hook_event_name: "PreToolUse", tool_name: "ExitPlanMode", cwd: $c, tool_input: {plan: $p}}' \
    | bash "$HOOK"
}

prompt() { # prompt <project> <mode>
  jq -nc --arg c "$HOME/work/$1" --arg m "$2" \
    '{hook_event_name: "UserPromptSubmit", permission_mode: $m, cwd: $c}' | bash "$HOOK"
}

@test "a complete base plan passes for an untyped project" {
  run gate untyped "$(base)"
  assert_success
  assert_output ''
}


# phases <n> -> a ## Phases section with n open lines and one ticked one.
phases() { printf '\n## Phases\n\n- [x] P1 done (#1)\n'; for i in $(seq "$1"); do printf -- '- [ ] P%s p\n' "$((i + 1))"; done; }

@test "a multi-phase plan that runs in one session is denied" {
  run gate untyped "$(base; printf '\nRun with /one-shot, one phase after another in this session.\n'; phases 2)"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial '2 open phases run as a chain'
  assert_output --partial 'never \"Run with /one-shot, one phase after another in this session\"'
  run gate untyped "$(base; printf '\nAll of this is harness work, run attended in a single session.\n'; phases 3)"
  assert_output --partial '3 open phases run as a chain'
}

@test "one open phase, or session words that run nothing, pass the chain check" {
  run gate untyped "$(base; printf '\nRun with /one-shot, one phase after another in this session.\n'; phases 1)"
  assert_output ''
  run gate untyped "$(base; printf '\nAnswers given in this session: none.\nP1 was built in this session.\n'; phases 2)"
  assert_output ''
  run gate untyped "$(base; printf '\nThe old text said "Run phases back to back in this session".\n'; phases 2)"
  assert_output ''
  run gate untyped "$(base; printf '\n```\nrun it all in this session\n```\n'; phases 2)"
  assert_output ''
  run gate untyped "$(base; printf '\nNever run phases in this session; file them as a chain.\n'; phases 2)"
  assert_output ''
}

@test "the chain check counts open phases as the queue does" {
  [ -r "$ROOT/.local/lib/plan-phases.sh" ] # the parser the hook sources
  run gate untyped "$(base; printf '\nRun them all in one session.\n\n## Phases\n\n* [ ] p1\n* [ ] p2\n')"
  assert_output --partial '2 open phases run as a chain'
  run gate untyped "$(base; printf '\nRun them all in one session.\n\n## Phases\n\n- [ ] p1\n  - [ ] a step inside p1\n')"
  assert_output ''
}

@test "a phase marker agent-queue add --plan would refuse is denied, one it accepts passes" {
  # POSITIVE CONTROL: a consumed result, a comma list and (independent) all pass.
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs the parser from P1)\n- [ ] P3 three (after 1, 2; needs both outputs)\n')"
  assert_output ''
  # NEGATIVE CONTROLS, each the parser's own refusal.
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1)\n')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial 'phase 2: (after 1) names no result it consumes'
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1, since it edits ship.sh)\n')"
  assert_output --partial 'waits on a shared file'
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one\n- [ ] P2 one\n- [ ] P3 three (after 1 and 2)\n')"
  assert_output --partial '(after 1 and 2) does not parse'
  # A run of one phase's sub-phases passes; any other range is denied with how to write it (ar-12455).
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one\n- [ ] P1a a\n- [ ] P1b b\n- [ ] P2 two (after 1a-1b; needs both)\n')"
  assert_output ''
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n- [ ] P3 three (after 1-2; needs both)\n')"
  assert_output --partial 'holds a range this cannot read'
  # A plan with no Phases checklist is never run through the parser.
  run gate untyped "$(base; printf '\nThe wait is (after 1) in prose.\n')"
  assert_output ''
}

@test "a chain of unmarked phases passes: a line's place is no wait, so it needs no marker (ar-10422)" {
  # The denial #6252 added (4+ open phases, one unmarked) is gone with the serial default it guarded.
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two\n- [ ] P3 three (after 1; needs the parser)\n- [ ] P4 four\n')"
  assert_output ''
  run gate untyped "$(base; phases 5)"
  assert_output ''
}

# removes <line> -> a base plan whose ## Changes carries <line> in place of its Removes: line (empty: none).
removes() { base | L="$1" awk '/^Removes: / { if (ENVIRON["L"] != "") print ENVIRON["L"]; next } 1'; }

@test "a plan with no Removes: line under ## Changes is denied, one naming items or none: <why> passes (Subtract First)" {
  # POSITIVE CONTROLS: items, a bullet, a label after a sentence, bold, and none with a reason.
  run gate untyped "$(removes 'Removes: the old reader in foo.sh (40 lines).')"
  assert_output ''
  run gate untyped "$(removes '- Removes: `bar.sh`, folded into baz.')"
  assert_output ''
  run gate untyped "$(removes 'Adds: about 80 lines. Removes: the duplicate loop in gates.sh.')"
  assert_output ''
  run gate untyped "$(removes '**Removes:** the shim.')"
  assert_output ''
  run gate untyped "$(removes 'Removes: `docs/old.md`')"
  assert_output ''
  run gate untyped "$(removes "$(printf 'Removes:\n\n- the old reader in foo.sh\n- its test')")"
  assert_output ''
  run gate untyped "$(removes 'Removes: None: one new doc row, nothing replaced.')"
  assert_output ''
  run gate untyped "$(removes 'Removes: nothing, the row is new and replaces no reader.')"
  assert_output ''
  # NEGATIVE CONTROLS: no line, a none with no reason, and a label only in backticks, a fence or another section.
  run gate untyped "$(removes '')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial '## Changes has no Removes: line'
  for l in 'Removes: nothing.' 'Removes: none' 'Removes: none: n/a' 'Removes: NONE: n/a' 'Removes: n/a'; do
    run gate untyped "$(removes "$l")"
    assert_output --partial 'plan-standard: 1 gap'
    assert_output --partial 'Removes: line says'
  done
  run gate untyped "$(removes 'Removes:')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial 'Removes: line is empty'
  run gate untyped "$(removes 'It reads the `Removes:` line.')"
  assert_output --partial '## Changes has no Removes: line'
  run gate untyped "$(removes "$(printf '```\nRemoves: an example.\n```')")"
  assert_output --partial '## Changes has no Removes: line'
  run gate untyped "$(removes ''; printf '\n## Notes\n\nRemoves: the old reader.\n')"
  assert_output --partial '## Changes has no Removes: line'
}

@test "an open phase that keeps an old path alive is denied unless it names its caller and the phase that deletes it" {
  ph() { base; printf '\n## Phases\n\n'; printf -- '- [ ] %s\n' "$@"; }
  for l in 'P1 port the verb, leave a one-line wrapper' 'P1 move the reader, keep the old one behind a shim' \
    'P1 add a compat layer for v1 callers' 'P1 fall back to bash when the binary is absent' \
    'P1 keep the old path for now' 'P1 port depth 2 helpers' 'P1 keep the wrapper, delete the shim' \
    'P1 keep a wrapper, deleted in P2'; do
    run gate untyped "$(ph "$l" 'P2 the rest')"
    assert_output --partial 'plan-standard: 1 gap'
    assert_output --partial 'keeps an old path alive'
    assert_output --partial '(wrapper for <caller>, deleted in P<n>)'
  done
  # POSITIVE CONTROLS: the named form, a removal, a negation, a word that only starts like one, and quoted text.
  for l in 'P1 port the verb (wrapper for fleet-bench, deleted in P2)' 'P1 drop the shim' \
    'P1 the bash fallback is deleted' 'P1 port it with no wrapper' 'P1 make the parser compatible with v2' \
    'P1 rename `fallback_path`' 'P1 the line "keep the old" goes in the doc'; do
    run gate untyped "$(ph "$l" 'P2 the rest')"
    assert_output ''
  done
  # A landed or deferred phase is not read.
  run gate untyped "$(base; printf '\n## Phases\n\n- [x] P1 leave a wrapper (#1)\n- [-] P2 keep a shim: deferred, ar-1\n- [ ] P3 the rest\n')"
  assert_output ''
  # The deleting phase must be another open phase of this plan.
  run gate untyped "$(ph 'P1 port it (wrapper for fleet-bench, deleted in P7)' 'P2 the rest')"
  assert_output --partial 'deleted in P7, which is no open phase of this plan'
  run gate untyped "$(ph 'P1 port it (wrapper for fleet-bench, deleted in P1)' 'P2 the rest')"
  assert_output --partial 'deleted in P1, which is this phase'
  run gate untyped "$(base; printf '\n## Phases\n\n- [x] P2 done (#1)\n- [ ] P1 port it (wrapper for fleet-bench, deleted in P2)\n')"
  assert_output --partial 'deleted in P2, which is no open phase of this plan'
}

edit() { # edit <file> <old> <new>: an Edit payload, as the tool sends it
  jq -nc --arg f "$1" --arg o "$2" --arg n "$3" \
    '{hook_event_name: "PreToolUse", tool_name: "Edit", tool_input: {file_path: $f, old_string: $o, new_string: $n}}' \
    | bash "$HOOK"
}

@test "an edit that defers a phase another waits on with (after N) is denied at edit time (ar-9988)" {
  plan="$HOME/.agent/plans/_live/p.md"
  mkdir -p "${plan%/*}"
  printf '# p\n\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs the parser from P1)\n' > "$plan"
  # NEGATIVE CONTROL (ar-9742): P1 deferred while P2 still waits on it.
  run edit "$plan" '- [ ] P1 one' '- [-] P1 one'
  assert_success
  assert_output --partial '"permissionDecision":"deny"'
  assert_output --partial 'phase 2: (after 1) waits on a deferred phase'
  # The same deferral with the wait dropped in one MultiEdit passes.
  run bash "$HOOK" < <(jq -nc --arg f "$plan" '{hook_event_name: "PreToolUse", tool_name: "MultiEdit", tool_input: {file_path: $f,
    edits: [{old_string: "- [ ] P1 one", new_string: "- [-] P1 one"}, {old_string: " (after 1; needs the parser from P1)", new_string: " (independent)"}]}}')
  assert_output ''
  # POSITIVE CONTROL: ticking a phase passes.
  run edit "$plan" '- [ ] P1 one' '- [x] P1 one (#1)'
  assert_output ''
  # A Write that leaves the marker unparseable is denied, under ~/.claude*/plans too.
  mkdir -p "$HOME/.claude-max/plans"; cp "$plan" "$HOME/.claude-max/plans/q.md"
  run bash "$HOOK" < <(jq -nc --arg f "$HOME/.claude-max/plans/q.md" '{hook_event_name: "PreToolUse", tool_name: "Write",
    tool_input: {file_path: $f, content: "# q\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1)\n"}}')
  assert_output --partial 'names no result it consumes'
}

@test "the edit-time check denies only a break: a failing plan, a new file, another path or the hook off pass (ar-9988)" {
  plan="$HOME/.agent/plans/p.md"
  mkdir -p "${plan%/*}"
  # A plan already failing can be fixed one edit at a time.
  printf '# p\n\n## Phases\n\n- [-] P1 one\n- [ ] P2 two (after 1; needs it)\n- [ ] P3 three (after 1)\n' > "$plan"
  run edit "$plan" '- [ ] P2 two (after 1; needs it)' '- [ ] P2 two (independent)'
  assert_output ''
  # A file not yet written is ExitPlanMode's to check; a non-plan path is never read.
  run edit "$HOME/.agent/plans/new.md" 'a' 'b'
  assert_output ''
  printf '## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs it)\n' > "$HOME/notes.md"
  run edit "$HOME/notes.md" '- [ ] P1' '- [-] P1'
  assert_output ''
  # An old_string the file lacks: the tool refuses the edit, the hook stays out of it.
  printf '# p\n\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs it)\n' > "$plan"
  run edit "$plan" 'not in the file' '- [-] P1 one'
  assert_output ''
}

# write <file> <content> -> the hook's answer to a Write of that plan file.
write() {
  jq -nc --arg f "$1" --arg c "$2" '{hook_event_name: "PreToolUse", tool_name: "Write", tool_input: {file_path: $f, content: $c}}' \
    | bash "$HOOK"
}

@test "a second plan written over a plan with ticked boxes is denied with a fresh name; the first plan stays (ar-10607)" {
  live="$HOME/.agent/plans/_live"
  mkdir -p "$live" "$HOME/.claude"
  # Claude Code's plan dir is a link to the _live store (claude-acct plans-store), so both paths are one file.
  ln -s "$live" "$HOME/.claude/plans"
  plan="$live/buzzing.md"
  printf '# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [x] P2 two (#2)\n- [ ] P3 three\n' > "$plan"
  first=$(cat "$plan")
  # NEGATIVE CONTROL: a new plan through the session's own path reopens P1 and P2.
  run write "$HOME/.claude/plans/buzzing.md" $'# new\n\n## Phases\n\n- [ ] P1 other\n- [ ] P2 more\n'
  assert_success
  assert_output --partial '"permissionDecision":"deny"'
  assert_output --partial 'has P1, P2 ticked as landed'
  assert_output --partial "write it to $HOME/.claude/plans/buzzing-2.md"
  [ "$(cat "$plan")" = "$first" ]
  # The fresh name is free and takes the new plan; a taken one moves the name on.
  run write "$live/buzzing-2.md" $'# new\n\n## Phases\n\n- [ ] P1 other\n- [ ] P2 more\n'
  assert_output ''
  : > "$live/buzzing-2.md"
  run write "$plan" $'# new\n\n## Phases\n\n- [ ] P1 other\n'
  assert_output --partial "write it to $live/buzzing-3.md"
  # POSITIVE CONTROL: a revision that keeps the ticked boxes ticked passes, and so does ticking P3.
  run write "$plan" $'# old, revised\n\n## Phases\n\n- [x] P1 one (#1)\n- [x] P2 two (#2)\n- [ ] P3 three\n- [ ] P4 four\n'
  assert_output ''
  run edit "$plan" '- [ ] P3 three' '- [x] P3 three (#3)'
  assert_output ''
  # An edit that unticks a box is the same fault; a box ticked inside a code fence is no phase.
  run edit "$plan" '- [x] P2 two (#2)' '- [ ] P2 two'
  assert_output --partial 'has P2 ticked'
  printf '# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n- [ ] P3 three\n\n```\n- [x] P9 example\n```\n' > "$plan"
  run edit "$plan" '- [x] P9 example' '- [ ] P9 example'
  assert_output ''
  # A box with a row mark is matched by it, as dispatch finds it: a step inserted above it passes. One with
  # none is matched by its number, as plan_landed places it, so the same insert above it is denied.
  printf '# old\n\n## Phases\n\n- [x] P1 one <!-- row:ar-1 --> (#1)\n- [ ] P2 two <!-- row:ar-2 -->\n' > "$plan"
  run edit "$plan" '- [x] P1 one' $'- [ ] P0 first <!-- row:ar-9 -->\n- [x] P1 one'
  assert_output ''
  printf '# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n' > "$plan"
  run edit "$plan" '- [x] P1 one' $'- [ ] P0 first\n- [x] P1 one'
  assert_output --partial 'has P1 ticked'
  # A new plan written to a path its plan left (archived) that done items still name is denied; a path no
  # item names is a new plan like any other.
  done_dir="$HOME/.agent/queue/done/2026-12-18"
  mkdir -p "$done_dir"
  printf 'slug: ar-1\nstatus: ok\nplan: %s\nphases: 1\npr: o/r#1\n---\nP1 one\n' "$live/gone.md" > "$done_dir/a-ar-1.md"
  run write "$live/gone.md" $'# new\n\n## Phases\n\n- [ ] P1 other\n'
  assert_output --partial 'done items still name the plan path'
  assert_output --partial "Write it to $live/gone-2.md"
  run write "$live/never.md" $'# new\n\n## Phases\n\n- [ ] P1 other\n'
  assert_output ''
}

@test "an open phase sized L or XL is denied, an all S or M plan passes (ar-7752)" {
  # NEGATIVE CONTROL: S, M, an unsized phase, a landed L phase and an L inside a fence all pass.
  run gate untyped "$(base; printf '\n## Phases\n\n- [x] P1 done #size/l (#1)\n- [ ] P2 two #size/s (independent)\n- [ ] P3 three #size/M (independent)\n- [ ] P4 four (independent)\n\n```\n- [ ] P9 example #size/l\n```\n')"
  assert_output ''
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one #size/s (independent)\n- [ ] P2 two #size/l (independent)\n')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial 'is sized L: split it into phases sized S or M'
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one #size/XL (independent)\n- [ ] P2 two #size/L\n')"
  assert_output --partial 'plan-standard: 2 gap'
  assert_output --partial 'is sized XL'
  # A word that only starts like a size tag is no size.
  run gate untyped "$(base; printf '\n## Phases\n\n- [ ] P1 one #size/large-ish (independent)\n')"
  assert_output ''
}

@test "plan mode gets the Chain and Phases rules, and no section list" {
  run prompt aninfra plan
  assert_success
  assert_output --partial 'additionalContext'
  assert_output --partial 'Chain: a plan with more than one'
  assert_output --partial 'Phases: a plan with more than one'
  assert_output --partial 'Owners: a plan whose'
  assert_output --partial 'Removes: a plan'
  refute_output --partial 'three rules'
  refute_output --partial 'Epic:'
  refute_output --partial '## Target'
  refute_output --partial 'Depth:'
  # The rule lines arrive without their Why: history.
  refute_output --partial 'Why:'
}

# A project with a board must name an epic( row; one without (every project above) is exempt.
labbed() {
  jq '.trackers.labbed = {"lab": "personal"}' "$HOME/.config/shared-hooks/project-map.json" > "$BATS_TEST_TMPDIR/m.json"
  mv "$BATS_TEST_TMPDIR/m.json" "$HOME/.config/shared-hooks/project-map.json"
  mkdir -p "$HOME/work/labbed" "$HOME/.notes/lab/projects/current/labbed"
  printf -- '- [ ] epic(ci): ci to standard #high <!-- id:lb-1 -->\n- [ ] fix(ci): a story #of/lb-1 #owner/agent <!-- id:lb-2 -->\n' > "$HOME/.notes/lab/projects/current/labbed/README.md"
}

@test "a project with a board needs an epic: line naming an epic row" {
  labbed
  run gate labbed "$(base)"
  assert_output --partial 'No epic: <id> line'
  run gate labbed "$(printf 'epic: lb-1\n\n'; base)"
  assert_success
  assert_output ''
}

@test "an epic: line naming a story or a missing id is denied" {
  labbed
  run gate labbed "$(printf 'epic: lb-2\n\n'; base)"
  assert_output --partial 'epic: lb-2 is not an epic( row'
  run gate labbed "$(printf 'epic: lb-999\n\n'; base)"
  assert_output --partial 'epic: lb-999 is not an epic( row'
}

@test "an epic: line inside a code fence does not count" {
  labbed
  run gate labbed "$(printf '```\nepic: lb-1\n```\n\n'; base)"
  assert_output --partial 'No epic: <id> line'
}

@test "an example checklist inside a code fence is not a second phase, so its epic may be a standing one" {
  labbed
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] one\n\n```\n- [ ] a\n- [ ] b\n```\n')"
  assert_output ''
}

@test "a stale agent-queue (no count line) falls back to the stricter rule, never a silent pass" {
  labbed
  printf '#!/bin/sh\nexit 0\n' > "$BATS_TEST_TMPDIR/stale-aq"
  chmod +x "$BATS_TEST_TMPDIR/stale-aq"
  plan="$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] one\n')"
  run gate labbed "$plan"
  assert_output ''
  _PP_AQ="$BATS_TEST_TMPDIR/stale-aq" run gate labbed "$plan"
  assert_output --partial 'is a standing'
}

@test "a plan with Phases needs a feature epic, not a standing to-standard one" {
  labbed
  printf -- '- [ ] epic(ci): move jobs to standard runners #high <!-- id:lb-3 -->\n' >> "$HOME/.notes/lab/projects/current/labbed/README.md"
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; phases 1)"
  assert_output --partial 'epic: lb-1 is a standing'
  run gate labbed "$(printf 'epic: lb-3\n\n'; base; phases 1)"
  assert_output ''
}

@test "a one-phase checklist may name a standing to-standard epic" {
  labbed
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] the task\n')"
  assert_output ''
}

@test "plan mode names the Epic: rule only where it is checked" {
  labbed
  run prompt labbed plan
  assert_output --partial 'Epic:'
  refute_output --partial 'Why:'
  rm -rf "$HOME/.notes/lab"
  run prompt labbed plan
  refute_output --partial 'Epic:'
}

@test "a machine with no lab sheets skips the epic check" {
  labbed
  rm -rf "$HOME/.notes/lab"
  run gate labbed "$(base)"
  assert_output ''
}

@test "a project with no board needs no epic line" {
  run gate untyped "$(base)"
  refute_output --partial 'epic'
}

# systems_stub: project-stage-check's systems (ci, ui), what an `epic: new` line's system is checked against.
systems_stub() {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/project-stage-check" <<'SH'
#!/usr/bin/env bash
[ "$2 $3" = "--list --json" ] && [ -z "${NO_SYSTEMS:-}" ] && echo '[{"id":"ci"},{"id":"ui"}]'
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/project-stage-check"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# epic_new <shortlist>: stubs for what an `epic: new` line is checked against: the systems, and the
# one shortlist `notes ptask similar --epic --json` prints (a JSON array); any other call prints nothing.
epic_new() {
  labbed
  systems_stub
  printf '%s\n' "$1" > "$BATS_TEST_TMPDIR/sim.json"
  cat > "$BATS_TEST_TMPDIR/bin/notes" <<SH
#!/usr/bin/env bash
[ -z "\${NO_SIMILAR:-}" ] || exit 1
case " \$* " in *" similar --epic --json "*) cat "$BATS_TEST_TMPDIR/sim.json" ;; esac
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/notes"
}

# owned <changes line> <owners line> -> a base plan whose Changes names a path and whose Reviewed has that Owners line.
owned() {
  base | sed "s|^Adds: .*|Adds: $1|" | { if [ -n "$2" ]; then sed "s|^- Overlap: .*|&\n- Owners: $2|"; else cat; fi; }
}

@test "a plan changing .local/bin needs an Owners: line (the Owners rule)" {
  run gate untyped "$(owned '`.local/bin/foo` (20 lines).' '')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial '## Changes names .local/bin/foo but ## Reviewed has no Owners: line'
  run gate untyped "$(owned '`.local/lib/foo.sh`.' '')"
  assert_output --partial 'names .local/lib/foo.sh'
  run gate untyped "$(owned '`~/.dotfiles-private/.local/bin/foo`.' '')"
  assert_output --partial 'names .local/bin/foo'
  run gate untyped "$(owned 'a script in `.local/src/notes-cli/x.rs`.' '')"
  assert_output --partial 'names .local/src/notes-cli/x.rs'
}

@test "an Owners: line with a real row key, writer file or store passes, and so does none: rg <query>" {
  run gate untyped "$(owned '`.local/bin/foo`.' '`kinds`, .local/src/fleet/src/queue/add.rs')"
  assert_success
  assert_output ''
  run gate untyped "$(owned '`.local/bin/foo`.' 'none: rg -n "my_fact" .local/bin')"
  assert_output ''
  # a store by its registry name
  run gate untyped "$(owned '`.local/bin/foo`.' '`kinds`, holds')"
  assert_output ''
}

@test "an Owners: line naming a missing row, a free-text none: or nothing is denied with the fault named" {
  run gate untyped "$(owned '`.local/bin/foo`.' 'kinds, no-such-row')"
  assert_output --partial 'Owners: line names no-such-row, no row key or writer file'
  refute_output --partial 'kinds,'
  run gate untyped "$(owned '`.local/bin/foo`.' 'none: nobody owns it')"
  assert_output --partial 'a none: names the search'
  run gate untyped "$(owned '`.local/bin/foo`.' 'none:')"
  assert_output --partial 'a none: names the search'
  run gate untyped "$(owned '`.local/bin/foo`.' ' ')"
  assert_output --partial 'Owners: line is empty'
  run gate untyped "$(owned 'one doc row.' 'no-such-row')"
  assert_output --partial 'Owners: line names no-such-row'
}

@test "a docs-only plan needs no Owners: line, and an Owners: line in a code fence does not count" {
  run gate untyped "$(base)"
  assert_output ''
  run gate untyped "$(owned '`.local/src/docs/planning.md` (4 lines).' '')"
  assert_output ''
  run gate untyped "$(owned '`.local/bin/foo`.' '' ; printf '\n```\nOwners: kinds\n```\n')"
  assert_output --partial 'has no Owners: line'
}

# rejected <changes> <line> -> a base plan with <changes> on Adds: and <line> for its Rejected: line.
rejected() { base | sed "s|^Adds: .*|Adds: $1|" | L="$2" awk '/^Rejected: / { if (ENVIRON["L"] != "") print ENVIRON["L"]; next } 1'; }

@test "a plan changing code needs a filled Rejected: line under ## Approach (the Rejected rule)" {
  local l
  for l in '' 'Rejected:' 'Rejected: none' 'Rejected: none: this is the only way' 'Rejected: n/a'; do
    run gate untyped "$(rejected '`src/foo.ts` (20 lines).' "$l")"
    assert_output --partial 'plan-standard: 1 gap'
    assert_output --partial '## Changes names src/foo.ts but ## Approach has no filled Rejected: line'
  done
  run gate untyped "$(rejected '`src/foo.ts`.' 'Rejected: a null guard at the caller, which leaves the bad write.')"
  assert_output ''
  run gate untyped "$(rejected '`src/foo.ts`.' "$(printf 'Rejected:\n\n- a retry, which hides the race')")"
  assert_output ''
  # Code by its extension, or by its place when it has none.
  for l in .zshrc.d/x.zsh game/Player.gd web/App.vue src/main.cpp .githooks/pre-commit scripts/release/deploy; do
    run gate untyped "$(rejected "a guard in \`$l\`." '')"
    assert_output --partial "## Changes names $l but ## Approach has no filled Rejected: line"
  done
  # A plan that changes only docs or data needs none.
  for l in docs/foo.md scripts/README.md .githooks/sensitive-tokens.txt app/config.json '~/.claude/transcripts/archive'; do
    run gate untyped "$(rejected "\`$l\` (4 lines)." '')"
    assert_output ''
  done
  # Nor does docs or data in the script tree (the Owners rule still reads it), but code beside it does.
  for l in .local/src/agent-queue/docs/contract.md .local/src/hub-core/prose-fields.txt; do
    run gate untyped "$(rejected "\`$l\` (4 lines)." '')"
    refute_output --partial 'no filled Rejected: line'
    run gate untyped "$(rejected "\`$l\`, \`.local/bin/foo\`." '')"
    assert_output --partial '## Changes names .local/bin/foo but ## Approach has no filled Rejected: line'
  done
}

@test "the Owners rule reads a bare directory, a wrapped line and a private writer path" {
  run gate untyped "$(owned 'a helper in .local/bin (30 lines).' '')"
  assert_output --partial 'names .local/bin but'
  run gate untyped "$(owned '`.local/bin/foo`.' 'kinds
  .local/src/fleet/src/queue/add.rs.')"
  assert_output ''
  run gate untyped "$(owned '`.local/bin/foo`.' 'kinds landed
')"
  assert_output ''
  run gate untyped "$(owned '`.local/bin/foo`.' 'kinds

An unlabelled paragraph, no-such-row.')"
  assert_output ''
}

@test "a missing Owners table or fact-owners leaves the Owners check off" {
  rm "$HOME/.local/src/docs/fleet-states.md"
  run gate untyped "$(owned '`.local/bin/foo`.' '')"
  assert_output ''
}

# proposal <title> <overlap> -> a base plan proposing <title>, with <overlap> on its Overlap: line.
proposal() {
  printf 'epic: new %s\n\n' "$1"
  base | sed "s|^- Overlap: .*|- Overlap: $2|"
}

@test "an epic: new proposal passes once its shortlist is named on Overlap:" {
  epic_new '[{"id":"lb-1","percent":40,"text":"x","kind":"row","owner":"human"},{"id":"","percent":30,"text":"y","kind":"row","owner":"human"},{"id":"lb-2","percent":35,"text":"z","kind":"row","owner":"agent"}]'
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'lb-1 is the ci standing epic, lb-2 a ci story.')"
  assert_success
  assert_output ''
}

@test "an epic: new proposal is denied for each shortlist id Overlap: does not name" {
  epic_new '[{"id":"lb-1","percent":40,"text":"x","kind":"row","owner":"human"},{"id":"lb-2","percent":35,"text":"z","kind":"row","owner":"agent"}]'
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'lb-1 is other work.'; echo; echo '- Existing: lb-2 is read here, not on Overlap.')"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial 'Overlap: under ## Reviewed does not name these rows'
  # Each missing row is printed inline with its owner, percent and text, so Overlap: needs no lookup.
  assert_output --partial 'lb-2 (agent, 35%): z'
  refute_output --partial 'lb-1 (human'
  refute_output --partial 'read each'
}

@test "an Overlap: line above ## Reviewed is not read, and the denial says where it goes; under ## Reviewed it passes" {
  long=$(printf 'w%.0s' {1..130})
  epic_new '[{"id":"lb-2","percent":35,"text":"'"$long"'","kind":"row","owner":"agent"}]'
  run gate labbed "$(printf 'epic: new epic(ui): a lobby the player can open\n\nOverlap: lb-2 is other work.\n\n'; base)"
  assert_output --partial 'plan-standard: 1 gap'
  assert_output --partial 'Overlap: under ## Reviewed does not name'
  assert_output --partial "lb-2 (agent, 35%): ${long:0:100}..."
  refute_output --partial "${long:0:101}"
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'lb-2 is other work.')"
  assert_success
  assert_output ''
}

@test "the shortlist is the one notes ptask add shows: its rows, epics and plans all need naming" {
  epic_new '[{"id":"lb-1","percent":90,"kind":"row"},{"id":"lb-2","percent":80,"kind":"row"},{"id":"lb-7","percent":12,"kind":"epic"},{"id":"lb-8","percent":14,"kind":"plan","text":"plan _live/p.md serves lb-8: lobby"},{"id":"lb-7","percent":11,"kind":"plan"}]'
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'lb-1, lb-2, lb-7 and lb-8 are other work.')"
  assert_output ''
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'lb-1 and lb-2 are other work.')"
  assert_output --partial 'lb-7 (epic, 12%); lb-8 (plan, 14%): plan _live/p.md serves lb-8: lobby'
  refute_output --partial 'lb-1 ('
}

@test "an epic: new proposal needs a listed system, no priority and a feature title" {
  epic_new '[]'
  run gate labbed "$(proposal 'epic(gameplay): school days' 'none.')"
  assert_output --partial 'names epic(gameplay), no system of labbed: one of ci,ui'
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open #low' 'none.')"
  assert_output --partial 'carries a priority, which notes refuses on an epic'
  run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'none.')"
  assert_output ''
  run gate labbed "$(proposal 'epic(ui): ui to standard' 'none.')"
  assert_output --partial 'title, which notes and project-stage-check file'
  run gate labbed "$(proposal 'epic(ui) a lobby' 'none.')"
  assert_output --partial 'is no epic(<system>): <outcome>'
  NO_SYSTEMS=1 run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'none.')"
  assert_output --partial 'printed no system list'
  NO_SIMILAR=1 run gate labbed "$(proposal 'epic(ui): a lobby the player can open' 'none.')"
  assert_output --partial 'printed no shortlist'
}

# other: a second board, code ot, whose sheet holds epic ot-1 and story ot-2, and whose one system is
# gameplay (labbed's, code lb, are ci and ui); the stub lists each board's own.
other() {
  epic_new '[]' '[]'
  jq '.trackers.other = {"lab": "personal", "code": "ot"} | .trackers.labbed.code = "lb"' "$HOME/.config/shared-hooks/project-map.json" > "$BATS_TEST_TMPDIR/m.json"
  mv "$BATS_TEST_TMPDIR/m.json" "$HOME/.config/shared-hooks/project-map.json"
  mkdir -p "$HOME/.notes/lab/projects/current/other"
  printf -- '- [ ] epic(gameplay): school days <!-- id:ot-1 -->\n- [ ] fix(gameplay): a story #of/ot-1 <!-- id:ot-2 -->\n' > "$HOME/.notes/lab/projects/current/other/README.md"
  cat > "$BATS_TEST_TMPDIR/bin/project-stage-check" <<'SH'
#!/usr/bin/env bash
case "$1" in other) echo '[{"id":"gameplay"}]' ;; *) echo '[{"id":"ci"},{"id":"ui"}]' ;; esac
SH
}

@test "a plan naming another project's epic is checked for that project, not the session's cwd (ar-5288)" {
  other
  run gate untyped "$(printf 'epic: ot-2\n\n'; base)"
  assert_output --partial 'gap(s) for other'
  assert_output --partial 'epic: ot-2 is not an epic( row'
  run gate untyped "$(printf 'epic: ot-1\n\n'; base)"
  assert_output ''
  # A fenced example above the real line is no epic: the real one is checked.
  run gate untyped "$(printf '```\nepic: ot-2\n```\nepic: ot-1\n\n'; base)"
  assert_output ''
  # Overlap lists other work, so with no epic: line it does not move an exempt project onto a board.
  run gate untyped "$(base | sed 's|^- Overlap: .*|- Overlap: ot-1 checked, unrelated.|')"
  assert_output ''
}

@test "an open phase naming another board's project is denied: one plan per board" {
  other
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] P1 (independent) other: the board edits\n')"
  assert_output --partial 'phase \"P1 (independent) other: the board edits\" changes other: split it into its own plan on the other board'
  # Its own project, a word that is no project, a done phase and a fenced example all pass.
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] P1 (independent) labbed: edits\n```\n- [ ] P9 other: example\n```\n')"
  assert_output ''
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [x] P1 other: done (#1)\n')"
  assert_output ''
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] P1 ci: the gate\n')"
  assert_output ''
  # No P<n> label, or a capitalized name, is still the other board.
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] other: the board edits\n')"
  assert_output --partial 'changes other: split it into its own plan on the other board'
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] P1a Other: the board edits\n')"
  assert_output --partial 'changes other:'
  # A project whose board is this plan's board passes.
  jq '.trackers.sibling = {"board": "labbed"}' "$HOME/.config/shared-hooks/project-map.json" > "$BATS_TEST_TMPDIR/m.json"
  mv "$BATS_TEST_TMPDIR/m.json" "$HOME/.config/shared-hooks/project-map.json"
  run gate labbed "$(printf 'epic: lb-1\n\n'; base; printf '\n## Phases\n\n- [ ] P1 sibling: edits\n')"
  assert_output ''
}

@test "an epic: new whose Overlap rows are another project's is checked on that board, else on the cwd's (ar-5288)" {
  other
  run gate labbed "$(proposal 'epic(gameplay): a lobby the player can open' 'ot-1 is the epic it grows.')"
  assert_output ''
  run gate labbed "$(proposal 'epic(gameplay): a lobby the player can open' 'none.')"
  assert_output --partial "no system of labbed: one of ci,ui; labbed is this session's board"
  run gate labbed "$(proposal 'epic(gameplay): a lobby the player can open' 'ot-1 and lb-2 are other work.')"
  assert_output --partial 'no system of labbed'
}

@test "an epic: new line inside a code fence is no proposal" {
  epic_new '[]'
  run gate labbed "$(printf '```\nepic: new epic(ui): a lobby\n```\n\n'; base)"
  assert_output --partial 'No epic: <id> line'
}

@test "plan mode injects once per session" {
  tp="$BATS_TEST_TMPDIR/t.jsonl"
  : > "$tp"
  run bash -c "jq -nc --arg c '$HOME/work/aninfra' --arg t '$tp' '{hook_event_name: \"UserPromptSubmit\", permission_mode: \"plan\", cwd: \$c, transcript_path: \$t}' | bash '$HOOK'"
  assert_output --partial 'additionalContext'
  printf '%s\n' "$output" >> "$tp"
  run bash -c "jq -nc --arg c '$HOME/work/aninfra' --arg t '$tp' '{hook_event_name: \"UserPromptSubmit\", permission_mode: \"plan\", cwd: \$c, transcript_path: \$t}' | bash '$HOOK'"
  assert_success
  assert_output ''
}

@test "plan mode on a board shows the Overlap shortlist before any denial, and says nothing when there is none (ar-8073)" {
  epic_new '[{"id":"lb-1","percent":90,"kind":"row","owner":"agent","text":"fix a lobby"},{"id":"lb-7","percent":12,"kind":"epic"}]'
  prompt_text() { jq -nc --arg c "$HOME/work/labbed" --arg p "$1" '{hook_event_name: "UserPromptSubmit", permission_mode: "plan", cwd: $c, prompt: $p}' | bash "$HOOK"; }
  run prompt_text 'build a lobby the player can open'
  assert_output --partial 'closest to this prompt'
  assert_output --partial 'lb-1 (agent, 90%): fix a lobby'
  assert_output --partial 'lb-7 (epic, 12%)'
  NO_SIMILAR=1 run prompt_text 'build a lobby'
  assert_output --partial 'Plan standard for labbed'
  refute_output --partial 'closest to this prompt'
  # more than 8 rows are cut to 8; an empty id is dropped and a missing percent prints 0
  epic_new "$(jq -nc '[range(12) | {id: "lb-\(. + 10)", percent: 50, kind: "row"}]')"
  run prompt_text 'build a lobby'
  assert_output --partial 'lb-17 ('
  refute_output --partial 'lb-18 ('
  epic_new '[{"id":"","percent":5},{"id":"lb-99","kind":"plan"}]'
  run prompt_text 'build a lobby'
  assert_output --partial 'lb-99 (plan, 0%)'
  refute_output --partial '-  ('
  # a session that already has the plan standard in its transcript gets nothing
  epic_new '[{"id":"lb-1","percent":90,"kind":"row"}]'
  tp="$BATS_TEST_TMPDIR/t.jsonl"
  echo 'Plan standard for labbed.' > "$tp"
  run bash -c "jq -nc --arg c '$HOME/work/labbed' --arg t '$tp' '{hook_event_name: \"UserPromptSubmit\", permission_mode: \"plan\", cwd: \$c, transcript_path: \$t, prompt: \"x lobby\"}' | bash '$HOOK'"
  assert_output ''
  epic_new '[]'
  run prompt_text 'build a lobby'
  refute_output --partial 'closest to this prompt'
  run prompt_text ''
  refute_output --partial 'closest to this prompt'
}

@test "other modes get nothing" {
  run prompt aninfra default
  assert_output ''
}

@test "a missing doc fails open" {
  rm "$HOME/.local/src/docs/planning.md"
  run gate aninfra "$(base)"
  assert_success
  assert_output ''
}

@test "an empty plan fails open" {
  run gate aninfra ''
  assert_success
  assert_output ''
}
