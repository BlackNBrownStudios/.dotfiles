#!/usr/bin/env bats
# skill-drift's usage findings for a skill that declares metadata.replaces: RETIRE when nobody
# does its work at all, UNUSED when the guard denied its hand form (demand it redirected), and
# BYPASSED when sessions typed the form without the skill. claude-recall is a fake that prints
# the stats JSON, so only skill-drift's reading of it is under test.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  DRIFT="$REPO_ROOT/.local/bin/skill-drift"
  export CLAUDE_SKILLS="$SANDBOX/skills" CLAUDE_MD="$SANDBOX/CLAUDE.md" XDG_CACHE_HOME="$SANDBOX/cache"
  export DOTFILES="$SANDBOX/pub" DOTFILES_PRIVATE="$SANDBOX/priv"
  mkdir -p "$DOTFILES" "$DOTFILES_PRIVATE"
  echo '# rules' > "$CLAUDE_MD"
  for s in owner plain used; do
    mkdir -p "$CLAUDE_SKILLS/$s"
    printf -- '---\nname: %s\ndescription: d\n---\nbody\n' "$s" > "$CLAUDE_SKILLS/$s/SKILL.md"
  done
  printf -- '---\nname: owner\ndescription: d\nmetadata:\n  replaces:\n    - match: zzhand\n      use: owner-cli\n---\nbody\n' > "$CLAUDE_SKILLS/owner/SKILL.md"
  export CLAUDE_RECALL="$SANDBOX/recall"
}

# recall <rows json> [covered_from]: a fake claude-recall whose stats has one used skill plus the
# given rows, over transcripts that reach back past the window unless covered_from says otherwise.
recall() {
  printf '#!/bin/sh\ncat <<'"'"'J'"'"'\n{"since":"2026-09-01T00:00:00","covered_from":"%s","skill_sessions":{"used":3},"rows":%s}\nJ\n' "${2:-2026-08-01T00:00:00}" "$1" > "$CLAUDE_RECALL"
  chmod +x "$CLAUDE_RECALL"
}

# Finding rows only: the legend under them names every code too.
findings() { "$DRIFT" 2>&1 | grep -E '^ *(RETIRE|UNUSED|BYPASSED) +[a-z]' || true; }

@test "a replaces skill nobody uses or types by hand is RETIRE; one without replaces is UNUSED" {
  recall '[]'
  run findings
  assert_line --regexp 'RETIRE.*owner'
  assert_line --regexp 'UNUSED.*plain'
  refute_line --regexp 'UNUSED.*owner'
  refute_line --partial 'used '
}

@test "a hand form the guard denied is demand, so the skill is UNUSED, never RETIRE" {
  recall '[{"kind":"denied","key":"owner","calls":4,"sessions":2}]'
  run findings
  assert_line --regexp 'UNUSED.*owner'
  refute_line --regexp 'RETIRE.*owner'
}

@test "a hand form typed before its row existed is work done by hand, so the skill is UNUSED, never RETIRE or BYPASSED" {
  recall '[{"kind":"prerow","key":"owner","calls":4,"sessions":2}]'
  run findings
  assert_line --regexp 'UNUSED.*owner'
  refute_line --regexp 'RETIRE.*owner'
  refute_line --partial 'BYPASSED'
}

@test "sessions that typed the form without the skill are BYPASSED, covered ones are not" {
  recall '[{"kind":"bypass","key":"owner","calls":5,"sessions":3,"covered_sessions":1}]'
  run findings
  assert_line --regexp 'BYPASSED.*owner.*2 of 3 sessions'
  refute_line --regexp 'RETIRE.*owner'
  recall '[{"kind":"bypass","key":"owner","calls":5,"sessions":3,"covered_sessions":3}]'
  run findings
  refute_line --partial 'BYPASSED'
}

@test "a window the transcripts do not reach back over judges no UNUSED or RETIRE, and says so once" {
  recall '[]' 2026-11-16T07:36:10
  run "$DRIFT"
  assert_line --partial 'covered from 2026-11-16T07:36:10, not the 90d window from 2026-09-01T00:00:00, so UNUSED and RETIRE are not judged'
  refute_line --regexp '^ *(RETIRE|UNUSED) +[a-z]'
  # BYPASSED counts calls that ran, so a short corpus still proves one
  recall '[{"kind":"bypass","key":"owner","calls":5,"sessions":3,"covered_sessions":1}]' 2026-11-16T07:36:10
  run findings
  assert_line --regexp 'BYPASSED.*owner'
}

@test "UNUSED is the listing cost: a paths, model-disabled or name-only skill is not UNUSED, RETIRE still is" {
  mkdir -p "$CLAUDE_SKILLS/scoped" "$CLAUDE_SKILLS/manual" "$CLAUDE_SKILLS/hidden"
  printf -- '---\nname: scoped\ndescription: d\npaths:\n  - "**/*.cs"\n---\nbody\n' > "$CLAUDE_SKILLS/scoped/SKILL.md"
  printf -- '---\nname: manual\ndescription: d\ndisable-model-invocation: true\n---\nbody\n' > "$CLAUDE_SKILLS/manual/SKILL.md"
  printf -- '---\nname: hidden\ndescription: d\n---\nbody\n' > "$CLAUDE_SKILLS/hidden/SKILL.md"
  export SKILL_SETTINGS="$SANDBOX/settings.json"
  echo '{"skillOverrides":{"hidden":"name-only","owner":"name-only"}}' > "$SKILL_SETTINGS"
  recall '[]'
  run findings
  assert_line --regexp 'UNUSED.*plain'
  refute_line --regexp 'UNUSED +(scoped|manual|hidden) '
  assert_line --regexp 'RETIRE.*owner'
}

# PROMOTE: a `status: draft` skill used past the toggle's bar (more than 5 sessions in 30 days).
# The fake recall answers every window the same, so only the reading of skill_sessions is tested.
promote_recall() {
  printf '#!/bin/sh\ncat <<'"'"'J'"'"'\n{"skill_sessions":%s,"rows":[]}\nJ\n' "$1" > "$CLAUDE_RECALL"
  chmod +x "$CLAUDE_RECALL"
}
promote_findings() { "$DRIFT" 2>&1 | grep -E '^ *PROMOTE +[a-z]' || true; }

@test "PROMOTE: a draft used in more than 5 sessions is reported, a listed skill and a quiet draft are not" {
  mkdir -p "$CLAUDE_SKILLS/drafty" "$CLAUDE_SKILLS/quiet"
  printf -- '---\nname: drafty\ndescription: d\nstatus: draft\ndisable-model-invocation: true\n---\nbody\n' > "$CLAUDE_SKILLS/drafty/SKILL.md"
  printf -- '---\nname: quiet\ndescription: d\nstatus: draft\ndisable-model-invocation: true\n---\nbody\n' > "$CLAUDE_SKILLS/quiet/SKILL.md"
  promote_recall '{"drafty":6,"quiet":5,"plain":9}'
  run promote_findings
  assert_line --regexp 'PROMOTE +drafty .*6 sessions'
  refute_line --regexp 'PROMOTE +quiet'
  refute_line --regexp 'PROMOTE +plain'
}

@test "PROMOTE: no counted use at all is not read as a draft with none" {
  mkdir -p "$CLAUDE_SKILLS/drafty"
  printf -- '---\nname: drafty\ndescription: d\nstatus: draft\n---\nbody\n' > "$CLAUDE_SKILLS/drafty/SKILL.md"
  promote_recall '{}'
  run promote_findings
  refute_output --partial 'PROMOTE'
}
