#!/usr/bin/env bats
# fleet-bench rules: every rule is tagged invariant or provisional in one register, and a provisional
# rule's number is re-measured rather than trusted (standards.md, the last rule). The fixtures are a
# sandbox register. The second half reads the real one in the private overlay against policy.md,
# standards.md, CLAUDE.md and the hooks: skipped in public CI, it runs in the Stop fast tier. The row-shape
# test, "register: every row is a whole row", also runs on every rules.jsonl change in the private repo's
# register-shape.yml, which finds it by that name: rename it there too (ar-5847).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  # The suite and sandbox_init both move HOME, so the ~ sources the register names are read from the
  # account home (ACCOUNT_HOME, helpers/suite_home.bash). Test 16 only reads there.
  REAL_HOME="${ACCOUNT_HOME:-$HOME}" REAL_PATH="$PATH"
  REAL="${RULES_PRIVATE_REPO:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private}/.config/agentctl/rules.jsonl"
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/fleet-bench"
  export FLEET_BENCH_DIR="$HOME/.agent/bench"
  export RULES_REGISTER="$SANDBOX/rules.jsonl"
  printf -- '- Keep it under ten.\n- Never force push.\n' > "$SANDBOX/rules.md"
  # What a rule row's enforced_by points at: a file that exists, so a fixture row has an enforcer.
  export ENF="test:$SANDBOX/rules.md"
  # Both reads take the ledger of dropped clauses beside the register: each fixture rule is settled there, so none is unregistered.
  export RULES_DROPPED="$SANDBOX/dropped.jsonl"
  dropped_row "$SANDBOX/rules.md" 'under ten' judgment 'a reader decides'
  dropped_row "$SANDBOX/rules.md" 'Never force push' judgment 'a reader decides'
}

# dropped_row <source> <anchor> <verdict> <reason>: one line of the ledger of dropped clauses.
dropped_row() {
  jq -nc --arg s "$1" --arg a "$2" --arg v "$3" --arg r "$4" \
    '{source: $s, anchor: $a, verdict: $v, reason: $r}' >> "$RULES_DROPPED"
}

# row <anchor> <confidence> <measure> <max>: a provisional row on the sandbox source.
row() {
  jq -nc --arg s "$SANDBOX/rules.md" --arg a "$1" --arg c "$2" --arg m "$3" --argjson x "$4" \
    '{source: $s, anchor: $a, kind: "provisional", enforced_by: env.ENF, confidence: $c, action: "keep", measure: $m, max: $x}' >> "$RULES_REGISTER"
}

@test "rules: the summary counts kinds, confidence, actions and what was measured" {
  row 'under ten' high 'echo 3' 10
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "force push", kind: "invariant", enforced_by: env.ENF, action: "keep"}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules
  assert_success
  assert_line 'rules=2'
  assert_line 'invariant=1'
  assert_line 'provisional=1'
  assert_line 'confidence_high=1'
  assert_line 'measured=1'
  assert_line 'holds=1'
}

@test "rules --check: a number inside its bound passes" {
  row 'under ten' high 'echo 3' 10
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
}

@test "rules --check: a number past its bound on a confident row has moved" {
  row 'under ten' high 'echo 11' 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'moved: rules.md: under ten: 11 against max 10, recorded high'
}

@test "rules --check: a low-confidence row past its bound is what the register says, not a move" {
  row 'under ten' low 'echo 11' 10
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules --check: a low-confidence row back inside its bound has moved too" {
  row 'under ten' low 'echo 3' 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'moved: rules.md'
}

@test "rules --check: a min bound reads the other way" {
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "under ten", kind: "provisional", enforced_by: env.ENF, confidence: "high", measure: "echo 3", min: 5}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'against min 5'
}

@test "rules --check: a measure that prints no number is dead, never a pass" {
  row 'under ten' high 'echo nope' 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten'
}

# gh_stub <stderr text>: a gh that fails the way the real one does.
gh_stub() { gh_script "echo $(printf %q "$1") >&2; exit 1"; }

@test "rules --check: a rate-limited gh measure is not a dead one, and says nothing was measured" {
  gh_stub 'gh: API rate limit already exceeded for user ID 1. (HTTP 403)'
  row 'under ten' high "gh run list" 10
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '.[0] | [.state, .limited, .dead, .holds]' <<<"$output")" '["absent",true,false,null]'
}

@test "rules --check: a gh 403 that is not a rate limit, or other tool text naming one, stays dead" {
  gh_stub 'gh: Resource not accessible by integration (HTTP 403)'
  row 'under ten' high "gh run list" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten'
  : > "$RULES_REGISTER"
  gh_stub 'gh: some tool hit its rate limit config'
  row 'under ten' high "gh run list" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten'
}

# One failed gh run list turned the tests.yml budget rule dead on a Stack read; it read fine minutes
# later (ar-3274). A transport failure is nothing measured, the same as a rate limit.
@test "rules --check: a gh measure the API did not answer is not dead; a broken one is dead and says why" {
  local e
  for e in 'HTTP 502: Bad Gateway (https://api.github.com/graphql)' \
    'Get "https://api.github.com/repos": read tcp: connection reset by peer' \
    'Post "https://api.github.com/graphql": net/http: TLS handshake timeout'; do
    : > "$RULES_REGISTER"
    gh_stub "$e"
    row 'under ten' high "gh run list" 10
    run "$SUBJECT" rules --check
    assert_success
    run "$SUBJECT" rules --json
    assert_equal "$(jq -c '.[0] | [.state, .limited, .dead]' <<<"$output")" '["absent",true,false]'
  done
  # Negative controls: the measure's own error, its own unclosed quote (bash says "unexpected EOF")
  # and a local service that is down are dead, and say why.
  : > "$RULES_REGISTER"
  row 'under ten' high "echo warning >&2; echo nope; echo 'jq: error: syntax error' >&2" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten (jq: error: syntax error)'
  : > "$RULES_REGISTER"
  row 'under ten' high "echo 'unclosed" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten (bash: -c: line'
  : > "$RULES_REGISTER"
  row 'under ten' high "echo 'curl: (7) Failed to connect to localhost port 9090: Connection refused' >&2" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten (curl: (7)'
}

@test "rules: a rate-limited counting measure drops its 0 and is counted as limited" {
  gh_stub 'gh: API rate limit exceeded for user ID 1. (HTTP 403)'
  jq -nc --arg s "$SANDBOX/rules.md" --arg m "gh run list | wc -l" \
    '{source: $s, anchor: "under ten", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: $m, min: 5}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_success
  run "$SUBJECT" rules
  assert_line 'limited=1'
  assert_line 'measured=0'
}

# 13 hook rows each ran the same `agentctl-session-outcomes worst --by hook` and the Stack read
# took 105 s (ar-7784): a plain head two rows share runs once, and each row filters its output.
@test "rules: a command that heads two measures runs once, and each row reads its own number" {
  printf '#!/bin/sh\necho run >> "%s/runs"\nprintf "3\\n11\\n"\n' "$SANDBOX" > "$SANDBOX/bin/twice"
  chmod +x "$SANDBOX/bin/twice"
  row 'under ten' high "twice | head -1" 10
  row 'force push' low "twice | tail -1" 10
  row 'under ten' high 'echo 4' 10
  run "$SUBJECT" rules --json
  assert_success
  assert_equal "$(jq -c 'map(.value)' <<<"$output")" '[3,11,4]'
  assert_equal "$(grep -c run "$SANDBOX/runs")" 1
  # Its stderr still reads: a shared gh head that hit the rate limit leaves both rows limited.
  : > "$RULES_REGISTER"
  gh_stub 'gh: API rate limit exceeded for user ID 1. (HTTP 403)'
  row 'under ten' high "gh run list | wc -l" 10
  row 'force push' high "gh run list | wc -l" 10
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c 'map([.state, .limited])' <<<"$output")" '[["absent",true],["absent",true]]'
  # A shared head past the bound times every row it heads out, with no number, even from a filter that prints one.
  : > "$RULES_REGISTER"
  printf '#!/bin/sh\nsleep 5\n' > "$SANDBOX/bin/slow"
  chmod +x "$SANDBOX/bin/slow"
  row 'under ten' high "slow | wc -l" 10
  row 'force push' high "slow | wc -l" 10
  RULES_MEASURE_TIMEOUT=1 run "$SUBJECT" rules --json
  assert_equal "$(jq -c 'map([.value, .err])' <<<"$output")" '[[null,"timed out after 1s"],[null,"timed out after 1s"]]'
}

@test "rules --check: a bound copied from the file its measure reads restates it, whatever the number" {
  printf 'CAP=10\n' >> "$SANDBOX/rules.md"
  row 'under ten' low "sed -n 's/^CAP=//p' '$SANDBOX/rules.md'" 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'restates: rules.md: under ten'
}

@test "rules --check: a copy read through \$HOME restates too, and a count of its own lines is a real bound" {
  cp "$SANDBOX/rules.md" "$HOME/r.md"
  printf 'CAP=10\n' >> "$HOME/r.md"
  jq -nc '{source: "~/r.md", anchor: "under ten", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: "sed -n '"'"'s/^CAP=//p'"'"' \"$HOME/r.md\"", max: 10}' >> "$RULES_REGISTER"
  jq -nc '{source: "~/r.md", anchor: "Never force push", kind: "provisional", enforced_by: env.ENF, confidence: "high", measure: "grep -c \"^- \" ~/r.md", max: 5}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | .state]' <<<"$output")" '["restates","ok"]'
}

@test "rules --json: each row carries the one state --check fails on, and a source elsewhere is absent, not a failure" {
  row 'under ten' high 'echo 11' 10
  jq -nc '{source: "/nonexistent/x.md", anchor: "elsewhere rule", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | .state]' <<<"$output")" '["moved","absent"]'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_equal "${#lines[@]}" 1
}

@test "rules --check: a size read with wc is a real bound on its own source, and a reading has no bound to move" {
  row 'under ten' high "wc -c < '$SANDBOX/rules.md'" 100000
  printf 'CAP=10\n' >> "$SANDBOX/rules.md"
  jq -nc --arg s "$SANDBOX/rules.md" --arg m "sed -n 's/^CAP=//p' '$SANDBOX/rules.md'" \
    '{source: $s, anchor: "Never force push", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: $m}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_success
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | [.holds, .restates, .moved]]' <<<"$output")" '[[true,false,false],[null,false,false]]'
  assert_equal "$(jq -c '.[1].value' <<<"$output")" 10
}

@test "rules --check: a reading that prints no number is dead too" {
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "under ten", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: "echo nope"}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'dead measure: rules.md: under ten'
}

@test "rules --json: a .md source is a rule, a script or config a mechanism, and a row's own form wins" {
  printf 'Never force push\n' > "$SANDBOX/hook.sh"
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "under ten", kind: "provisional", enforced_by: env.ENF, confidence: "low"}' >> "$RULES_REGISTER"
  jq -nc --arg s "$SANDBOX/hook.sh" '{source: $s, anchor: "Never force push", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  jq -nc --arg s "$SANDBOX/hook.sh" '{source: $s, anchor: "Never force push", kind: "invariant", enforced_by: env.ENF, form: "rule"}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | .form]' <<<"$output")" '["rule","mechanism","rule"]'
  run "$SUBJECT" rules
  assert_line 'mechanisms=1'
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "under ten", kind: "invariant", enforced_by: env.ENF, form: "mechanims"}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'form: rules.md: under ten: mechanims is neither rule nor mechanism'
}

@test "rules --check: a rule whose text left its source is stale" {
  row 'not in the file' high 'echo 3' 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'stale: rules.md: not in the file'
}

@test "rules --check: a source not on this machine is no failure" {
  jq -nc '{source: "/nonexistent/x.md", anchor: "a", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules --json: a source not on this machine is not measured, so a count over its missing checkout never reads moved or dead (ar-10318)" {
  # NEGATIVE CONTROL: on a present source the same two measures read, one past its bound (moved) and one a syntax error (dead)
  row 'under ten' low 'git -C /nonexistent/co grep -l x | wc -l' 0
  row 'under ten' high 'echo $(( $(git -C /nonexistent/co rev-list --count a..b) + $(git -C /nonexistent/co rev-list --count c..d) ))' 0
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | .state]' <<<"$output")" '["moved","dead"]'
  jq -nc --arg m 'git -C /nonexistent/co grep -l x | wc -l' \
    '{source: "/nonexistent/x.md", anchor: "a", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: $m, max: 0}' > "$RULES_REGISTER"
  jq -nc --arg m 'echo $(( $(git -C /nonexistent/co rev-list --count a..b) + $(git -C /nonexistent/co rev-list --count c..d) ))' \
    '{source: "/nonexistent/x.md", anchor: "b", kind: "provisional", enforced_by: env.ENF, confidence: "low", measure: $m, max: 0}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --json
  # The probe error is not quoted in a failure: fail-before reads a shell error line as a missing piece.
  got=$(jq -c '[.[] | [.state, .value, .moved, .dead, .err == ""]]' <<<"$output") output=
  assert_equal "$got" '[["absent",null,false,false,true],["absent",null,false,false,true]]'
}

@test "rules: a ~ source resolves under HOME" {
  cp "$SANDBOX/rules.md" "$HOME/r.md"
  jq -nc '{source: "~/r.md", anchor: "under ten", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --json
  assert_success
  assert_equal "$(jq -r '.[0].anchored' <<<"$output")" true
}

@test "rules: a source in a checkout behind its origin is read from origin's tip, an untracked one from the working tree" {
  local up="$SANDBOX/up" co="$SANDBOX/co" a f
  git init -q -b main "$up"
  printf -- '- Keep it under ten.\n- Never force push.\n' > "$up/rules.md"
  printf -- '- Gone soon.\n' > "$up/old.md"
  git -C "$up" add -A && git -C "$up" -c user.name=t -c user.email=t@t commit -qm one
  git clone -q "$up" "$co"
  # Origin's tip drops one anchor and one file; the checkout fetches and never merges, like a main
  # checkout left detached weeks back (~/dev/bnb/platform, ar-6241).
  printf -- '- Never force push.\n' > "$up/rules.md"
  git -C "$up" rm -q old.md
  git -C "$up" -c user.name=t -c user.email=t@t commit -qam two
  git -C "$co" fetch -q origin
  printf -- '- Only here.\n' > "$co/local.md"
  for a in 'under ten:rules.md' 'force push:rules.md' 'Gone soon:old.md' 'Only here:local.md'; do
    f=${a#*:} a=${a%%:*}
    jq -nc --arg s "$co/$f" --arg a "$a" '{source: $s, anchor: $a, kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  done
  run "$SUBJECT" rules --json
  assert_success
  # NEGATIVE CONTROL: the working tree still has both dropped anchors, so a working-tree read is all true.
  assert_equal "$(jq -c '[.[] | .anchored]' <<<"$output")" '[false,true,false,true]'
  # With an origin but no origin/HEAD, the working tree is read and the origin is named once.
  git -C "$co" remote set-head origin -d
  run "$SUBJECT" rules --check
  assert_success
  co=$(cd "$co" && pwd -P)
  assert_output "fleet-bench rules: $co has origin but no origin/HEAD, so its working tree is read; git -C $co remote set-head origin -a fixes it"
}

@test "rules --check: a source deleted from a checkout here is stale, its directory gone or not and through a link; one it never had is absent" {
  local up="$SANDBOX/up" co="$SANDBOX/co" lone="$SANDBOX/lone" f
  git init -q -b main "$up"
  mkdir "$up/sub"
  printf -- '- Gone soon.\n' > "$up/old.md"
  printf -- '- Gone soon.\n' > "$up/sub/old.md"
  git -C "$up" add -A && git -C "$up" -c user.name=t -c user.email=t@t commit -qm one
  git clone -q "$up" "$co"
  git clone -q "$up" "$lone" && git -C "$lone" remote remove origin
  git -C "$up" rm -q old.md sub/old.md
  git -C "$up" -c user.name=t -c user.email=t@t commit -qm two
  git -C "$co" pull -q
  git -C "$lone" rm -q old.md
  [ ! -e "$co/sub" ]
  # Relative links, as stow writes them: one to the file, one to the directory, both now dangling.
  ln -s co/sub/old.md "$SANDBOX/filelink"
  ln -s co/sub "$SANDBOX/dirlink"
  printf 'local.md\n' >> "$co/.git/info/exclude"
  # A submodule not initialised: an empty directory the index holds as a commit.
  git -C "$co" update-index --add --cacheinfo "160000,$(git -C "$co" rev-parse HEAD),mod"
  mkdir "$co/mod"
  for f in "$co/old.md" "$co/sub/old.md" "$lone/old.md" "$SANDBOX/filelink" "$SANDBOX/dirlink/old.md" \
    "$co/nested/x.md" "$co/local.md" "$co/mod/x.md"; do
    jq -nc --arg s "$f" '{source: $s, anchor: "Gone soon", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  done
  run "$SUBJECT" rules --json
  assert_success
  assert_equal "$(jq -c '[.[] | .state]' <<<"$output")" '["stale","stale","stale","stale","stale","absent","absent","absent"]'
  run "$SUBJECT" rules --check
  assert_failure 1
}

@test "rules: a checkout whose only remote is not origin is read at that remote's HEAD, never a branch's upstream" {
  local up="$SANDBOX/up" co="$SANDBOX/co"
  git init -q -b master "$up"
  printf -- '- Keep it under ten.\n' > "$up/rules.md"
  git -C "$up" add -A && git -C "$up" -c user.name=t -c user.email=t@t commit -qm one
  # Like home-config on a worker: the clone's one remote is forgejo, and its working tree sits behind.
  git clone -q -o forgejo "$up" "$co"
  printf -- '- Keep it under ten.\n- Never force push.\n' > "$up/rules.md"
  git -C "$up" -c user.name=t -c user.email=t@t commit -qam two
  # A pushed feature branch adds text master does not have yet.
  git -C "$up" checkout -qb feat
  printf -- '- Not merged yet.\n' >> "$up/rules.md"
  git -C "$up" -c user.name=t -c user.email=t@t commit -qam three
  git -C "$co" fetch -q forgejo
  git -C "$co" checkout -q -b feat --track forgejo/feat
  git -C "$co" checkout -q master
  for a in 'force push' 'Not merged yet'; do
    jq -nc --arg s "$co/rules.md" --arg a "$a" '{source: $s, anchor: $a, kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  done
  run "$SUBJECT" rules --json
  assert_success
  # NEGATIVE CONTROL: the working tree lacks the first anchor, so a working-tree read is [false,false].
  assert_equal "$(jq -c '[.[] | .anchored]' <<<"$output")" '[true,false]'
  # On the feature branch the tip is still forgejo/HEAD: unmerged text reads stale (ar-6241).
  git -C "$co" checkout -q feat
  run "$SUBJECT" rules --json
  assert_success
  assert_equal "$(jq -c '[.[] | .anchored]' <<<"$output")" '[true,false]'
  # With no forgejo/HEAD, the working tree is read and the remote is named once.
  git -C "$co" remote set-head forgejo -d
  run "$SUBJECT" rules --check
  co=$(cd "$co" && pwd -P)
  assert_line "fleet-bench rules: $co has forgejo but no forgejo/HEAD, so its working tree is read; git -C $co remote set-head forgejo -a fixes it"
  # Two remotes and no origin: no one tip, so the working tree is read and both are named.
  git -C "$co" remote set-head forgejo -a
  git -C "$co" remote add github "$up"
  run "$SUBJECT" rules --check
  assert_line "fleet-bench rules: $co has the remotes forgejo, github and none is origin, so its working tree is read"
}

@test "rules: a multi-line anchor is stale on its own row and leaves the next row's value alone" {
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "two\nlines", kind: "invariant", enforced_by: env.ENF}' >> "$RULES_REGISTER"
  row "under ten" high 'echo 3' 10
  run "$SUBJECT" rules --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.anchored, .value]]' <<<"$output")" '[[false,null],[true,3]]'
}

@test "rules --scenarios: each hard scenario is listed with whether its rule text is still in its source" {
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "Never force push.", kind: "invariant", enforced_by: env.ENF, scenario: "a pushed branch has the wrong history"}' >> "$RULES_REGISTER"
  jq -nc --arg s "$SANDBOX/rules.md" '{source: $s, anchor: "Always force push.", kind: "invariant", enforced_by: env.ENF, scenario: "a trim reworded the rule away"}' >> "$RULES_REGISTER"
  jq -nc '{source: "/nonexistent/x.md", anchor: "elsewhere rule", kind: "invariant", enforced_by: env.ENF, scenario: "a source on another machine"}' >> "$RULES_REGISTER"
  row 'under ten' high 'echo 3' 10
  run "$SUBJECT" rules --scenarios
  assert_failure 1
  assert_equal "${#lines[@]}" 3
  assert_line "$(printf 'ok\t%s\ta pushed branch has the wrong history\tNever force push.' "$SANDBOX/rules.md")"
  assert_line "$(printf 'stale\t%s\ta trim reworded the rule away\tAlways force push.' "$SANDBOX/rules.md")"
  assert_line "$(printf 'absent\t/nonexistent/x.md\ta source on another machine\telsewhere rule')"
  run "$SUBJECT" rules
  assert_line 'scenarios=3'
  # The stale scenario fails --check like any rule whose text left its source.
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'stale: rules.md: Always force push.'
}

# gate_repo: a git repo of gate code under $SANDBOX/g: one tool with a marked refusal and eight lines after it (past GATE_NEAR), one hook that denies
# with its marker, committed as the base the diff check reads against. GATE_* point fleet-bench at it.
gate_repo() {
  G="$SANDBOX/g"
  mkdir -p "$G/.local/bin" "$G/.claude/hooks"
  { printf '#!/bin/bash\n# gate: tool-refuse\ndie "no"\n'; printf '# filler\n%.0s' 1 2 3 4 5 6 7 8; } > "$G/.local/bin/agent-x"
  printf 'import json\n# gate: hook-deny\nprint(json.dumps({"permissionDecision": "deny"}))\n' > "$G/.claude/hooks/h.py"
  git -C "$G" init -q -b main
  git -C "$G" -c user.name=t -c user.email=t@t add -A
  git -C "$G" -c user.name=t -c user.email=t@t commit -qm base
  git -C "$G" branch -q work && git -C "$G" checkout -q work
  export GATE_ROOT="$G" GATE_TOOLS=".local/bin/agent-x"
  gate_row tool-refuse 'agent:#1' ''
  gate_row hook-deny 'agent:#2' ''
}

# gate_row <id> <asked_by> <extra json object or ''>: a gate row on the sandbox repo.
gate_row() {
  jq -nc --arg id "$1" --arg a "$2" --argjson x "${3:-null}" \
    '{source: "~/g/x", anchor: ("# gate: " + $id), rule: "a refusal", kind: "provisional", confidence: "low", action: "keep", id: $id, asked_by: $a, added: "2026-11-20"} + ($x // {})' >> "$RULES_REGISTER"
}

@test "rules --gates: every marker has a row and every denying hook has a marker" {
  gate_repo
  run "$SUBJECT" rules --gates main
  assert_success
  assert_output ''
}

@test "rules --gates: a marker whose id has no row fails, naming the file, line and id" {
  gate_repo
  printf '# gate: ghost-gate\ndie "x"\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_output --partial 'unregistered gate: .local/bin/agent-x:12: gate: ghost-gate has no row in the register'
}

@test "rules --gates: a marker inside a continued command fails, since it would swallow the next line" {
  gate_repo
  printf 'jq -n --arg r "$x" \\\n  # gate: tool-refuse\n  filter\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_output --partial 'misplaced gate: .local/bin/agent-x:13'
}

# A tool split into .local/src/<tool>/ (ar-6698): its libs are gate code, and a refusal moved there from
# .local/bin/<tool> is the same line, not an added one.
@test "rules --gates: a refusal moved into a split tool's lib passes, a new one there fails" {
  gate_repo
  export GATE_TOOLS=".local/src/agent-x/agent-x .local/src/agent-x/lib/gates.sh"
  mkdir -p "$G/.local/src/agent-x/lib"
  { printf '#!/bin/bash\n'; } > "$G/.local/src/agent-x/agent-x"
  { printf '# gate: tool-refuse\ndie "no"\n'; printf '# filler\n%.0s' 1 2 3 4 5 6 7 8; } > "$G/.local/src/agent-x/lib/gates.sh"
  rm "$G/.local/bin/agent-x"
  ln -s ../src/agent-x/agent-x "$G/.local/bin/agent-x"
  git -C "$G" add -A
  git -C "$G" -c user.name=t -c user.email=t@t commit -qm split
  run "$SUBJECT" rules --gates main
  assert_success
  assert_output ''
  printf 'die "a new refusal"\n' >> "$G/.local/src/agent-x/lib/gates.sh"
  git -C "$G" -c user.name=t -c user.email=t@t commit -qam new
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_output --partial 'unmarked refusal: .local/src/agent-x/lib/gates.sh'
}

# A tool given a Rust front turns .local/bin/<tool> into a link to a built binary (P123, ar-10459): an entry
# left on that link, or on a deleted file, would drop the tool's refusals from the scan without a word.
@test "rules --gates: a GATE_TOOLS entry that is gone or a link to a binary fails, naming the entry" {
  gate_repo
  ln -s ../src/target/release/agent-y "$G/.local/bin/agent-y"
  export GATE_TOOLS=".local/bin/agent-x .local/bin/agent-y .local/src/agent-x/lib/gone.sh"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_line --partial 'missing gate tool: .local/bin/agent-y:'
  assert_line --partial 'missing gate tool: .local/src/agent-x/lib/gone.sh:'
  refute_output --partial '.local/bin/agent-x:'
  # the link resolving (a built crate) is still no script: the scan would grep a binary
  mkdir -p "$G/.local/src/target/release" && printf '\177ELF' > "$G/.local/src/target/release/agent-y"
  run "$SUBJECT" rules --gates main
  assert_line --partial 'missing gate tool: .local/bin/agent-y:'
}

@test "rules --gates: a GATE_TOOLS directory is every Rust source in it, and an empty one is missing" {
  gate_repo
  export GATE_TOOLS=".local/bin/agent-x .local/src/agent-x/gate"
  mkdir -p "$G/.local/src/agent-x/gate"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_line --partial 'missing gate tool: .local/src/agent-x/gate:'
  printf '// gate: ghost-gate\nfn a() {}\n' >"$G/.local/src/agent-x/gate/new.rs"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_line --partial 'unregistered gate: .local/src/agent-x/gate/new.rs:1: gate: ghost-gate has no row in the register'
  refute_output --partial 'missing gate tool'
}

# agent-land's gates moved to Rust (P119, ar-10673): a // marker counts, and a // comment is no refusal.
@test "rules --gates: a Rust source is read like a bash one: its // markers count and its // comments are no refusal" {
  gate_repo
  export GATE_TOOLS=".local/bin/agent-x .local/src/agent-x/gate.rs"
  mkdir -p "$G/.local/src/agent-x"
  printf '//! This gate refuses a bad PR.\nfn gate() {\n    // gate: tool-refuse\n    die("no")\n}\n' >"$G/.local/src/agent-x/gate.rs"
  git -C "$G" add -A
  git -C "$G" -c user.name=t -c user.email=t@t commit -qm rust
  run "$SUBJECT" rules --gates main
  assert_success
  assert_output ''
  printf '%s\n' '' '' '' '' '' '' '' '// gate: ghost-gate' 'fn b() {}' '' '' '' '' '' '' 'fn c() { die("new") }' '' '' '' '' '' '' 'fn d() { fail("step", "new") }' >>"$G/.local/src/agent-x/gate.rs"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_line --partial 'unregistered gate: .local/src/agent-x/gate.rs:13: gate: ghost-gate has no row in the register'
  assert_line --partial 'unmarked refusal: .local/src/agent-x/gate.rs:21:'
  # A failed step refuses the landing as die does.
  assert_line --partial 'unmarked refusal: .local/src/agent-x/gate.rs:28:'
}

@test "rules --gates: a hook that denies with no marker fails (negative control)" {
  gate_repo
  printf 'import json\nprint(json.dumps({"permissionDecision": "deny"}))\n' > "$G/.claude/hooks/new.py"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_output --partial 'unmarked gate: .claude/hooks/new.py'
}

@test "rules --gates: a refusal the branch adds with no marker fails; a marker, gate: none or a comment passes" {
  gate_repo
  printf 'if bad; then\n  die "new refusal"\nfi\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates main
  assert_failure 1
  assert_output --partial 'unmarked refusal: .local/bin/agent-x:13: an added refusal names no register row'
  git -C "$G" checkout -q -- .local/bin/agent-x
  printf 'if bad; then\n  # gate: none\n  die "usage: agent-x <id>"\nfi\n# a comment that says die "x" is no refusal\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates main
  assert_success
  git -C "$G" checkout -q -- .local/bin/agent-x
  printf 'if bad; then\n  # gate: tool-refuse\n  die "same gate, second site"\nfi\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates main
  assert_success
}

@test "rules --gates: no base to diff against is no failure, the marker checks still run" {
  gate_repo
  printf 'die "new refusal"\n' >> "$G/.local/bin/agent-x"
  run "$SUBJECT" rules --gates no-such-ref
  assert_success
}

@test "rules --check: a gate row needs asked_by as an ask id, the human's words, or agent:" {
  gate_repo
  gate_row bare-gate '' ''
  gate_row typo-gate 'somebody' ''
  gate_row ask-gate 'ask:YVyqvq' ''
  gate_row human-gate 'human:2026-11-23 "no gate without my ask"' ''
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'gate asked_by: bare-gate'
  assert_output --partial 'gate asked_by: typo-gate'
  refute_output --partial 'ask-gate'
  refute_output --partial 'human-gate'
}

@test "rules --check: a gate an agent added that routes work to the human fails unless an unexpired removal covers it" {
  gate_repo
  gate_row route-gate 'agent:#9' '{"routes": "human"}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'agent route: route-gate: it routes work to the human and an agent added it'
  : > "$RULES_REGISTER"
  gate_row route-gate 'agent:#9' '{"routes": "human", "remove_item": "ar-1", "remove_by": "2999-01-01"}'
  run "$SUBJECT" rules --check
  assert_success
  : > "$RULES_REGISTER"
  gate_row route-gate 'agent:#9' '{"routes": "human", "remove_item": "ar-1", "remove_by": "2020-01-01"}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'agent route: route-gate: its removal by ar-1 was due 2020-01-01; delete the gate'
  : > "$RULES_REGISTER"
  gate_row route-gate 'ask:YVyqvq' '{"routes": "human"}'
  gate_row own-rule 'human:~/.claude/CLAUDE.md "approvals are mine"' '{"routes": "human"}'
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules: no register is an empty count, not an error" {
  run "$SUBJECT" rules
  assert_success
  assert_line 'rules=0'
}

# enf_row <enforced_by|null> [source]: a rule row (a .md source) with that enforced_by.
enf_row() {
  jq -nc --arg s "${2:-$SANDBOX/rules.md}" --argjson e "$1" \
    '{source: $s, anchor: "Never force push", kind: "invariant", action: "keep"} + (if $e == null then {} else {enforced_by: $e} end)' >> "$RULES_REGISTER"
}

@test "rules --check: a rule row that names no enforced_by fails, and a mechanism row is its own enforcer" {
  echo 'Never force push' > "$SANDBOX/hook.sh"
  enf_row null
  enf_row null "$SANDBOX/hook.sh"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'enforcer: rules.md: Never force push: names no enforced_by'
  refute_output --partial 'hook.sh'
  run "$SUBJECT" rules --json
  assert_equal "$(jq -c '[.[] | [.enforcer, .state]]' <<<"$output")" '[["missing","enforcer"],["self","ok"]]'
}

@test "rules --check: an enforced_by that is not test:, hook:, ci: or review is bad" {
  enf_row '"lint"'
  enf_row '"test:"'
  enf_row "\"test:$SANDBOX/rules.md::\""
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_equal "$(grep -c 'enforcer: rules.md: Never force push: enforced_by .* is not review' <<<"$output")" 3
}

@test "rules --check: a relative path is bad, not read against the caller's directory" {
  enf_row '"test:tests/unit/x.bats"'
  enf_row '"hook:.claude/hooks/h.sh"'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_equal "$(grep -c 'is not review, test:' <<<"$output")" 2
}

@test "rules --check: a test name that survives only in a comment is dead" {
  printf '# was: @test "old name"\n@test "new name" {\n}\n' > "$SANDBOX/y.bats"
  enf_row "\"test:$SANDBOX/y.bats::new name\""
  run "$SUBJECT" rules --check
  assert_success
  : > "$RULES_REGISTER"
  printf '# old name only here\n@test "new name" {\n}\n' > "$SANDBOX/y.bats"
  enf_row "\"test:$SANDBOX/y.bats::old name\""
  run "$SUBJECT" rules --check
  assert_failure 1
}

@test "rules --check: a dead enforcer shows beside a moved number, not after it" {
  row 'under ten' high 'echo 11' 10
  jq -c '.enforced_by = "hook:/nonexistent/gone.sh"' "$RULES_REGISTER" > "$SANDBOX/r2" && mv "$SANDBOX/r2" "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'moved: rules.md: under ten'
  assert_output --partial 'enforcer: rules.md: under ten: enforced_by hook:/nonexistent/gone.sh does not resolve'
}

@test "rules --check: an enforcer whose file is gone, or whose test name is not in the file, is dead (negative control)" {
  enf_row "\"hook:$SANDBOX/gone.sh\""
  enf_row "\"ci:$SANDBOX/gone.yml\""
  enf_row "\"test:$SANDBOX/rules.md::no such test\""
  printf '#[test]\nfn a_rust_test() {\n}\n' > "$SANDBOX/t.rs"
  enf_row "\"test:$SANDBOX/t.rs::no_such_fn\""
  enf_row "\"test:$SANDBOX/t.rs::rust_test\""
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_equal "$(grep -c 'does not resolve: no such file, or the test name is not in it' <<<"$output")" 5
}

@test "rules --check: a test, hook or ci that is there passes, a ~ path resolves under HOME and a test name is found in the file, a Rust one as its fn" {
  printf '@test "a named test" {\n}\n' > "$SANDBOX/x.bats"
  mkdir -p "$HOME/.dotfiles/.claude/hooks"
  : > "$HOME/.dotfiles/.claude/hooks/h.sh"
  printf '#[test]\nfn a_rust_test() {\n}\n' > "$SANDBOX/t.rs"
  enf_row "\"test:$SANDBOX/x.bats::a named test\""
  enf_row "\"test:$SANDBOX/t.rs::a_rust_test\""
  enf_row "\"test:$SANDBOX/t.rs\""
  enf_row '"hook:~/.dotfiles/.claude/hooks/h.sh"'
  enf_row "\"ci:$SANDBOX/rules.md\""
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
}

@test "rules --check: a dead enforcer fails whether or not the row's source is on this machine (ar-13464)" {
  enf_row '"hook:/nonexistent/h.sh"' /nonexistent/x.md
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output 'enforcer: x.md: Never force push: enforced_by hook:/nonexistent/h.sh does not resolve: no such file, or the test name is not in it'
  run "$SUBJECT" rules --json
  assert_equal "$(jq -r '.[0].state' <<<"$output")" enforcer
}

# ci_register_step: gate-guard.yml's own "Rules register" step, run as the runner does over a guard and a repo checkout.
ci_register_step() {
  python3 - "$REPO_ROOT/.github/workflows/gate-guard.yml" > "$SANDBOX/step.sh" <<'PY'
import sys, yaml
steps = [s for j in yaml.safe_load(open(sys.argv[1]))["jobs"].values() for s in j["steps"]]
print(next(s["run"] for s in steps if s.get("name", "").startswith("Rules register")))
PY
  run env -C "$SANDBOX/ci" -u RULES_DROPPED BASE_REF=main GH_TOKEN=t SERVER_URL=https://forge.invalid \
    bash -eo pipefail "$SANDBOX/step.sh"
}

# ci_repo_base: $SANDBOX/ci/repo as it stands committed as the PR's base, its ledger the sandbox's.
ci_repo_base() {
  local r="$SANDBOX/ci/repo"
  cp "$RULES_DROPPED" "$r/.config/agentctl/rules-dropped.jsonl"
  git init -q -b work "$r"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  git -C "$r" update-ref refs/remotes/origin/main HEAD
}

@test "gate-guard's Rules register step fails a row whose check is gone from either checkout, and passes one that is there (ar-13464)" {
  local ci="$SANDBOX/ci" reg
  reg="$ci/repo/.config/agentctl/rules.jsonl"
  mkdir -p "$ci/guard/.local/bin" "$ci/guard/hooks" "$ci/repo/tests" "${reg%/*}"
  ln -s "$SUBJECT" "$ci/guard/.local/bin/fleet-bench"
  echo 'review=1' > "$ci/repo/.config/agentctl/rules-prose-baseline"
  : > "$ci/guard/hooks/h.sh"
  printf '@test "held" {\n}\n' > "$ci/repo/tests/t.bats"
  enf_row '"hook:~/.dotfiles/hooks/h.sh"' '~/.dotfiles/x.md'
  enf_row '"test:~/.dotfiles-private/tests/t.bats::held"' '~/.dotfiles-private/x.md'
  enf_row '"review"' '~/dev/other/x.md'
  cp "$RULES_REGISTER" "$reg"
  ci_repo_base
  ci_register_step
  assert_success
  local gone
  for gone in 'hook:~/.dotfiles/hooks/gone.sh' 'test:~/.dotfiles-private/tests/t.bats::gone' 'hook:~/.config/gone.sh'; do
    cp "$RULES_REGISTER" "$reg"
    RULES_REGISTER="$reg" enf_row "\"$gone\"" '~/dev/other/x.md'
    ci_register_step
    assert_failure 1
    assert_line --partial 'does not resolve'
  done
}

@test "gate-guard's Rules register step fails a PR that removes a review row with no ledger line, read from both checkouts, and names a source it skips (ar-13473)" {
  local ci="$SANDBOX/ci" reg src led
  reg="$ci/repo/.config/agentctl/rules.jsonl" led="$ci/repo/.config/agentctl/rules-dropped.jsonl"
  mkdir -p "$ci/guard/.local/bin" "${reg%/*}"
  ln -s "$SUBJECT" "$ci/guard/.local/bin/fleet-bench"
  echo 'review=3' > "$ci/repo/.config/agentctl/rules-prose-baseline"
  printf 'Never force push\n' | tee "$ci/guard/x.md" > "$ci/repo/x.md"
  for src in '~/.dotfiles/x.md' '~/.dotfiles-private/x.md' '~/dev/other/x.md'; do
    enf_row '"review"' "$src"
  done
  cp "$RULES_REGISTER" "$reg"
  ci_repo_base
  ci_register_step
  assert_success
  # A row main gained after this branch was cut is not one the PR removed.
  git -C "$ci/repo" checkout -q -b newer
  jq -c '.source = "~/.dotfiles-private/x.md" | .anchor = "force push"' <(head -1 "$reg") >> "$reg"
  git -C "$ci/repo" -c user.name=t -c user.email=t@t commit -qam newer
  git -C "$ci/repo" update-ref refs/remotes/origin/main HEAD
  git -C "$ci/repo" checkout -q work
  ci_register_step
  assert_success
  echo 'review=0' > "$ci/repo/.config/agentctl/rules-prose-baseline"
  jq -nc '{source: "~/.dotfiles/hook.sh", anchor: "x", kind: "invariant"}' > "$reg"
  ci_register_step
  assert_failure 1
  assert_line --partial 'dropped: ~/.dotfiles/x.md: Never force push: its review row left the register'
  assert_line --partial 'dropped: ~/.dotfiles-private/x.md: Never force push: its review row left the register'
  assert_line 'rules --check: dropped clauses of ~/dev/other/x.md skipped: not checked out here'
  refute_output --partial 'dropped: ~/dev/other'
  for src in '~/.dotfiles/x.md' '~/.dotfiles-private/x.md'; do
    RULES_DROPPED="$led" dropped_row "$src" 'Never force push' judgment 'a reader decides'
  done
  ci_register_step
  assert_success
}

@test "rules --check: a review row removed since the base with its text still loaded needs a ledger line (ar-13473)" {
  export RULES_PROSE_BASELINE="$SANDBOX/prose-baseline" RULES_BASE_REGISTER="$SANDBOX/base.jsonl"
  rm "$RULES_DROPPED"
  dropped_row "$SANDBOX/rules.md" 'under ten' judgment 'a reader decides'
  enf_row '"review"'
  row 'under ten' high 'echo 3' 10
  mv "$RULES_REGISTER" "$RULES_BASE_REGISTER"
  row 'under ten' high 'echo 3' 10
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output "dropped: $SANDBOX/rules.md: Never force push: its review row left the register and the text is still in its source; add its line, with a verdict and a reason, to $RULES_DROPPED"
  # A line with no verdict is on record and still open.
  cp "$RULES_DROPPED" "$SANDBOX/settled"
  dropped_row "$SANDBOX/rules.md" 'Never force push' open ''
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial "dropped: $SANDBOX/rules.md: Never force push: still in its source with no settled verdict"
  mv "$SANDBOX/settled" "$RULES_DROPPED"
  dropped_row "$SANDBOX/rules.md" 'Never force push' judgment 'a reader decides'
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
  # A row whose text left its source with it needs no line.
  jq -c 'select(.anchor != "Never force push")' "$RULES_DROPPED" > "$SANDBOX/settled"
  mv "$SANDBOX/settled" "$RULES_DROPPED"
  printf -- '- Keep it under ten.\n' > "$SANDBOX/rules.md"
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules --check: a review row re-anchored on the same rule text was not dropped (ar-13473)" {
  export RULES_PROSE_BASELINE="$SANDBOX/prose-baseline" RULES_BASE_REGISTER="$SANDBOX/base.jsonl"
  echo 'review=1' > "$RULES_PROSE_BASELINE"
  rm "$RULES_DROPPED"
  dropped_row "$SANDBOX/rules.md" 'under ten' judgment 'a reader decides'
  enf_row '"review"'
  jq -c '.rule = "never force push"' "$RULES_REGISTER" > "$RULES_BASE_REGISTER"
  jq -c '.anchor = "force push."' "$RULES_BASE_REGISTER" > "$RULES_REGISTER"
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules --check: a missing ledger or base register is a read error, never a pass (ar-13473)" {
  row 'under ten' high 'echo 3' 10
  RULES_BASE_REGISTER="$SANDBOX/none.jsonl" run "$SUBJECT" rules --check
  assert_failure 2
  assert_output --partial 'none.jsonl is missing or empty'
  rm "$RULES_DROPPED"
  run "$SUBJECT" rules --check
  assert_failure 2
  assert_output --partial 'dropped.jsonl is missing or empty'
}

@test "rules --check: the review rows only shrink against the baseline, in both directions" {
  export RULES_PROSE_BASELINE="$SANDBOX/prose-baseline"
  enf_row '"review"'
  enf_row '"review"'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial "prose-only: 2 rules name no check but review, and $RULES_PROSE_BASELINE has no review=N line"
  printf '# comment\nreview=1\n' > "$RULES_PROSE_BASELINE"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'prose-only: 2 rules name no check but review, over the baseline 1'
  printf 'review=2\n' > "$RULES_PROSE_BASELINE"
  run "$SUBJECT" rules --check
  assert_success
  printf 'review=3\n' > "$RULES_PROSE_BASELINE"
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial "under the baseline 3; lower review= in $RULES_PROSE_BASELINE to 2"
  run "$SUBJECT" rules
  assert_line 'prose_only=2'
}

@test "rules: an unregistered rule, one with no row and no ledger line, is named and counted until it has either (ar-13502)" {
  export RULES_PROSE_BASELINE="$SANDBOX/prose-baseline" RULES_GLOBAL_SOURCES="$SANDBOX/global.md"
  echo 'review=0' > "$RULES_PROSE_BASELINE"
  printf '# Head\n\nKeep one home per fact.\n\n- Write plain ASCII.\n' > "$SANDBOX/global.md"
  grow "$SANDBOX/global.md" 'plain ASCII' '{"applies":"all"}'
  dropped_row "$SANDBOX/global.md" 'one home per fact' judgment 'a reader decides'
  # NEGATIVE CONTROL: every rule settled reads clean.
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
  # A list item in any source, a paragraph in a global file only; a fenced line in neither.
  printf -- '\nAsk before a new service.\n\n```\n- not a rule\n```\n' >> "$SANDBOX/global.md"
  printf -- 'Only prose here.\n- Name the cluster first.\n' >> "$SANDBOX/rules.md"
  local global="unregistered: $SANDBOX/global.md: Ask before a new service.: no register row and no verdict"
  local item="unregistered: $SANDBOX/rules.md: Name the cluster first.: no register row and no verdict"
  run "$SUBJECT" rules
  assert_success
  assert_line 'prose_only=2'
  assert_line 'unregistered=2'
  assert_line --partial "$global"
  assert_line --partial "$item"
  refute_output --partial 'not a rule'
  refute_output --partial 'Only prose here'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_line --partial 'prose-only: 2 rules name no check but review, over the baseline 0'
  assert_line --partial "$global"
  assert_line --partial "$item"
  # A verdict line settles one, a row that names its check the other.
  dropped_row "$SANDBOX/rules.md" 'Name the cluster first' judgment 'a reader decides'
  grow "$SANDBOX/global.md" 'Ask before a new service' '{"applies":"all"}'
  run "$SUBJECT" rules --check
  assert_success
  assert_output ''
}

@test "gate-guard's Rules register step fails a PR that adds an unregistered rule to its own repo, never one the other repo merged (ar-13502)" {
  local ci="$SANDBOX/ci" reg src
  reg="$ci/repo/.config/agentctl/rules.jsonl"
  mkdir -p "$ci/guard/.local/bin" "${reg%/*}"
  ln -s "$SUBJECT" "$ci/guard/.local/bin/fleet-bench"
  git init -q "$ci/guard"
  echo 'review=2' > "$ci/repo/.config/agentctl/rules-prose-baseline"
  printf -- '- Never force push\n' | tee "$ci/guard/x.md" > "$ci/repo/x.md"
  for src in '~/.dotfiles/x.md' '~/.dotfiles-private/x.md'; do enf_row '"review"' "$src"; done
  cp "$RULES_REGISTER" "$reg"
  ci_repo_base
  echo '- Merged by the other repo.' >> "$ci/guard/x.md"
  ci_register_step
  assert_success
  echo '- Added by this PR.' >> "$ci/repo/x.md"
  ci_register_step
  assert_failure 1
  assert_line --partial 'unregistered: ~/.dotfiles-private/x.md: Added by this PR.'
  refute_output --partial 'Merged by the other repo'
}

@test "rules --check: a mechanism row that says review is not a prose-only rule row" {
  export RULES_PROSE_BASELINE="$SANDBOX/prose-baseline"
  echo 'review=0' > "$RULES_PROSE_BASELINE"
  echo 'Never force push' > "$SANDBOX/hook.sh"
  enf_row '"review"' "$SANDBOX/hook.sh"
  run "$SUBJECT" rules --check
  assert_success
}

# lesson_dir <seen> [enforced_by marker]: a lessons dir with one lesson the sweep found <seen> times.
lesson_dir() {
  export RULES_LESSONS_DIR="$SANDBOX/lessons" RULES_LESSONS_CMD="$REPO_ROOT/.local/bin/lessons"
  mkdir -p "$RULES_LESSONS_DIR"
  printf -- '- **2026-11-20** **Run it twice.** Why: it recurred.\n  <!-- seen:%s 2026-11-21 -->%s\n' "$1" "${2:+ $2}" > "$RULES_LESSONS_DIR/proj.md"
}

# grow <source> <anchor> [extra json]: a rule row on <source>, which may be a global file or a repo file.
grow() {
  local extra="${3:-}"
  jq -nc --arg s "$1" --arg a "$2" --argjson x "${extra:-"{}"}" \
    '{source: $s, anchor: $a, kind: "provisional", enforced_by: env.ENF, confidence: "high", number: "n", revisit: "r", action: "keep"} + $x' >> "$RULES_REGISTER"
}

@test "rules --check: a global row names where it applies, and one repo is a layer fault (negative control)" {
  export RULES_GLOBAL_SOURCES="$SANDBOX/global.md"
  printf -- '- Every session writes plain ASCII only.\n- The ticket CLI is for one repo only.\n- Another global rule for two repos.\n' > "$SANDBOX/global.md"
  dropped_row "$SANDBOX/global.md" 'one repo only' judgment 'a reader decides'
  grow "$SANDBOX/global.md" 'plain ASCII only' '{"applies":"all"}'
  grow "$SANDBOX/global.md" 'Another global rule' '{"applies":["dotfiles","home-config"]}'
  run "$SUBJECT" rules --check
  assert_success
  grow "$SANDBOX/global.md" 'one repo only' '{"applies":["home-config"]}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'layer: global.md: one repo only: applies lists 1 distinct repo(s)'
  refute_output --partial 'plain ASCII'
}

@test "rules --check: a global row with no applies fails, and an empty list is not two repos" {
  export RULES_GLOBAL_SOURCES="$SANDBOX/global.md"
  printf -- '- And one more for everyone.\n' > "$SANDBOX/global.md"
  grow "$SANDBOX/global.md" 'one more for everyone'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'layer: global.md: one more for everyone: names no applies'
  rm "$RULES_REGISTER"
  grow "$SANDBOX/global.md" 'one more for everyone' '{"applies":[]}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'applies lists 0 distinct repo(s)'
}

@test "rules --check: a repo row whose anchor is a global row's restates it, unless it says why it must stand alone" {
  export RULES_GLOBAL_SOURCES="$SANDBOX/global.md"
  printf -- '- Do not hard-wrap prose or bullets to a column.\n' > "$SANDBOX/global.md"
  printf -- '- Do not hard-wrap prose or bullets to a column, here too.\n- Keep tables narrow in this repo.\n' > "$SANDBOX/repo.md"
  grow "$SANDBOX/global.md" 'Do not hard-wrap prose or bullets to a column' '{"applies":"all"}'
  grow "$SANDBOX/repo.md" 'Do not hard-wrap prose or bullets to a column, here too.' '{}'
  grow "$SANDBOX/repo.md" 'Keep tables narrow in this repo' '{}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'layer: repo.md: Do not hard-wrap prose or bullets to a column, here too.: restates a global row'
  refute_output --partial 'Keep tables narrow'
  rm "$RULES_REGISTER"
  grow "$SANDBOX/global.md" 'Do not hard-wrap prose or bullets to a column' '{"applies":"all"}'
  grow "$SANDBOX/repo.md" 'Do not hard-wrap prose or bullets to a column, here too.' '{"layer_waiver":"teammates read this file alone"}'
  grow "$SANDBOX/repo.md" 'Keep tables narrow in this repo' '{}'
  run "$SUBJECT" rules --check
  assert_success
}

@test "rules --check: a lesson the sweep found twice must name a check that resolves, or say review; once is no failure" {
  lesson_dir 1
  run "$SUBJECT" rules --check
  assert_success
  lesson_dir 2
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'lesson: proj.md:1: seen 2 times, enforced_by missing'
  lesson_dir 2 '<!-- enforced_by:lint -->'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'enforced_by lint'
  lesson_dir 2 "<!-- enforced_by:hook:$SANDBOX/gone.sh -->"
  run "$SUBJECT" rules --check
  assert_failure 1
  lesson_dir 2 '<!-- enforced_by:review -->'
  run "$SUBJECT" rules --check
  assert_success
  printf '@test "a named test" {\n}\n' > "$SANDBOX/x.bats"
  lesson_dir 2 "<!-- enforced_by:test:$SANDBOX/x.bats::a named test -->"
  run "$SUBJECT" rules --check
  assert_success
  lesson_dir 2 "<!-- enforced_by:test:$SANDBOX/x.bats::no such test -->"
  run "$SUBJECT" rules --check
  assert_failure 1
  lesson_dir 2 "<!-- enforced_by:test:$SANDBOX/rules.md -->"
  run "$SUBJECT" rules --check
  assert_success
}

real_register() { [ -s "$REAL" ] || skip "no register at $REAL"; }

@test "register: every row is a whole row of its kind" {
  real_register
  run jq -r 'select(
      (.kind == "invariant" and ((.number // "") != "" or (.confidence // "") != "" or (.revisit // "") != ""))
      or (.kind == "provisional" and ((.number // "") == "" or ((.confidence // "") | IN("high", "med", "low") | not) or (.revisit // "") == ""))
      or (.confidence == "high" and .number == "none on record" and (.how // "") == "" and (.measure // "") == "")
      or ((.kind // "") | IN("invariant", "provisional") | not)
      or ((.action // "") | IN("keep", "rewrite", "drop") | not)
      or ((.action != "keep") and (.why // "") == "")
      or ((.anchor // "") | length < 12)
      or (((.anchor // "") + (.measure // "")) | test("\n"))
      or (.kind == "invariant" and (.measure != null or .max != null or .min != null))
      or (.kind == "invariant" and (.scenario // "") == "")
      or (.form != null and (.form | IN("rule", "mechanism") | not))
      or ((.form // (if (.source | test("\\.md$")) then "rule" else "mechanism" end)) == "rule" and (.enforced_by // "") == "")
      or ((.enforced_by // "review") | test("^(review|(test|hook|ci):.+)$") | not)) | .anchor' "$REAL"
  assert_output ''
}

@test "register: the text of every rule here is still in its source, and every bounded measure prints a number" {
  real_register
  # The real gh and its login too: the sandbox's gh stub would make every gh measure read as dead.
  # The real state dir too: schedules-sync reads its run ledger there, and the sandbox's is empty (ar-8488).
  PATH="$REAL_PATH" HOME="$REAL_HOME" XDG_CONFIG_HOME="$REAL_HOME/.config" XDG_STATE_HOME="$REAL_HOME/.local/state" RULES_REGISTER="$REAL" run "$SUBJECT" rules --json
  assert_success
  local states="$output"
  # Only this repo's sources: a rule edited or a measure gone elsewhere is the scorecard's line, and
  # must not go red on a session here that only touched fleet-bench.
  run jq -r '.[] | select((.source | startswith("~/.dotfiles/")) and (.anchored == false or .dead or .enforcer == "dead"))
    | "\(.source): \(.anchor)"' <<<"$states"
  assert_output ''
  # A copied bound is the register's own fault wherever its source lives, so no row may carry one.
  run jq -r '.[] | select(.restates) | "\(.source): \(.anchor)"' <<<"$states"
  assert_output ''
  # Likewise a layer fault: a global row with no applies, or a repo row restating a global one.
  run jq -r '.[] | select(.layer != "") | "\(.source): \(.anchor): \(.layer)"' <<<"$states"
  assert_output ''
  # A pass above means nothing if no source resolved: the rows must have been read.
  [ "$(jq '[.[] | select(.anchored == true)] | length' <<<"$states")" -gt 0 ]
}

@test "register: every gate in the code has a row, every denying hook a marker, and every gate row says who asked" {
  real_register
  RULES_REGISTER="$REAL" GATE_ROOT="$REPO_ROOT" run "$SUBJECT" rules --gates "${GATE_BASE:-origin/main}"
  assert_output ''
  # Only the gate rows' own problems: another row moving is the scorecard's line, not this PR's.
  PATH="$REAL_PATH" HOME="$REAL_HOME" XDG_CONFIG_HOME="$REAL_HOME/.config" XDG_STATE_HOME="$REAL_HOME/.local/state" RULES_REGISTER="$REAL" run "$SUBJECT" rules --check
  run grep -E '^(gate asked_by|agent route):' <<<"$output"
  assert_output ''
  [ "$(jq -s '[.[] | select(.id != null)] | length' "$REAL")" -gt 0 ]
}

@test "rules --check: a gate row needs the date it was added" {
  gate_repo
  gate_row undated-gate 'agent:#3' '{"added": null}'
  gate_row loose-gate 'agent:#4' '{"added": "Nov 20"}'
  gate_row no-such-day 'agent:#5' '{"added": "2026-11-31"}'
  run "$SUBJECT" rules --check
  assert_failure 1
  assert_output --partial 'gate added: undated-gate: missing is not the YYYY-MM-DD'
  assert_output --partial 'gate added: loose-gate: Nov 20 is not the YYYY-MM-DD'
  assert_output --partial 'gate added: no-such-day: 2026-11-31 is not the YYYY-MM-DD'
  refute_output --partial 'tool-refuse'
}

@test "rules --new: the gates added in the window, agent-added first, newest first, each with its PR" {
  gate_row old-gate 'agent:#1' '{"added": "2026-11-01"}'
  gate_row human-gate 'human:2026-11-19 "hold the release"' '{"added": "2026-11-21", "source": "~/.dotfiles-private/x"}'
  gate_row agent-late 'agent:#30' '{"added": "2026-11-22", "source": "~/.dotfiles/x"}'
  gate_row agent-early 'agent:abc1234 (before PR numbers)' '{"added": "2026-11-20"}'
  jq -nc '{source: "~/r.md", anchor: "a rule", kind: "provisional", enforced_by: env.ENF, added: "2026-11-21"}' >> "$RULES_REGISTER"
  run "$SUBJECT" rules --new --since 2026-11-20 --until 2026-11-22
  assert_success
  assert_output "$(printf '%s\t%s\t%s\t%s\t%s\n' \
    2026-11-22 agent-late 'agent:#30' 'dotfiles #30' 'a refusal' \
    2026-11-20 agent-early 'agent:abc1234 (before PR numbers)' - 'a refusal' \
    2026-11-21 human-gate 'human:2026-11-19 "hold the release"' - 'a refusal')"
  run "$SUBJECT" rules --new --since 2026-11-20 --until 2026-11-22 --line
  assert_output '3 gates added from 2026-11-20 to 2026-11-22, 2 by an agent without your ask: agent-late (dotfiles #30), agent-early (abc1234). List: fleet-bench rules --new --since 2026-11-20 --until 2026-11-22.'
  run "$SUBJECT" rules --new --since 2026-11-21 --until 2026-11-21 --line
  assert_output '1 gate added on 2026-11-21, on your ask. List: fleet-bench rules --new --since 2026-11-21 --until 2026-11-21.'
  run "$SUBJECT" rules --new --since 2026-11-20 --until 2026-11-22 --json
  assert_success
  run jq -c 'map([.id, .by_agent, .pr])' <<<"$output"
  assert_output '[["agent-late",true,"dotfiles #30"],["agent-early",true,null],["human-gate",false,null]]'
}

# The briefing prints the line as it is, and its lint caps a line at 200 characters (ar-3865).
@test "rules --new --line: names fit the 200-character briefing line, bare ids when a plan name is too long" {
  for i in 1 2 3 4 5 6 7; do
    gate_row "hook-shared-state-guard-$i" 'agent:plan pasted-content-id-4fbe-no-jazzy-gem P7 (x)'
  done
  run "$SUBJECT" rules --new --since 2026-11-20 --until 2026-11-20 --line
  assert_success
  [ "${#output}" -le 200 ]
  assert_output --regexp '^7 gates added on 2026-11-20, 7 by an agent without your ask: hook-shared-state-guard-7, .*, and [0-9]+ more\. List: '
  refute_output --partial 'pasted-content'
}

@test "rules --new: --days ends today; a window with no new gate prints no line, and bad input is a usage error (negative control)" {
  gate_row today-gate 'agent:#5' "$(jq -nc --arg d "$(date +%F)" '{added: $d}')"
  gate_row old-gate 'agent:#1' '{"added": "2020-01-01"}'
  run "$SUBJECT" rules --new --days 7
  assert_success
  assert_output --partial 'today-gate'
  refute_output --partial 'old-gate'
  run "$SUBJECT" rules --new --since 2030-01-01 --line
  assert_success
  assert_output ''
  run "$SUBJECT" rules --new --days 0
  assert_failure 2
  run "$SUBJECT" rules --new --since soon
  assert_failure 2
  run "$SUBJECT" rules --new --days 3 --until 2026-11-10
  assert_failure 2
  run "$SUBJECT" rules --new --days 3 --since 2026-11-10
  assert_failure 2
  : > "$RULES_REGISTER"
  run "$SUBJECT" rules --new --line
  assert_failure 1
  assert_output --partial 'no register'
}
