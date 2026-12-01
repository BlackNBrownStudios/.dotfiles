#!/usr/bin/env bats
# fleet-bench rules --changed: every rule line a merged PR added or removed. Which PRs merged is the PR
# store's (the schedules-sync stub); GitHub's files and diffs come from a gh stub, the private repo's diffs
# from a Forgejo curl stub (an excerpt of dotfiles #1179, the PR that added "never explain ... unless asked"),
# and two sandbox clones stand in for the config repos.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/fleet-bench"
  export BENCH_LIB_DIR="$REPO_ROOT/.local/lib" BENCH_SO_LIB="$REPO_ROOT/.local/lib/session-outcomes.sh"
  # The public repo lands on GitHub; the private one on Forgejo (git.example.test), with the GitHub
  # mirror as a second remote, as ~/.dotfiles-private does.
  pub="$SANDBOX/pub" priv="$SANDBOX/priv"
  git init -q "$pub" && git -C "$pub" remote add origin https://github.com/o/.dotfiles.git
  git init -q "$priv" && git -C "$priv" remote add origin https://git.example.test/o/.dotfiles-private.git
  git -C "$priv" remote add github https://github.com/o/.dotfiles-private.git
  export BENCH_CANARY_CONFIG_REPOS="$pub:$priv" GH_FIX="$SANDBOX/gh"
  export SO_FORGEJO_HOSTS=git.example.test FORGEJO_TOKEN=tok SO_CURL="$SANDBOX/bin/fj-curl"
  mkdir -p "$GH_FIX"
  # The PR store: each repo's merged PRs, under the key of the forge it lands on.
  ss_answer prs.o_.dotfiles.out '[
    {"number": 1100, "title": "docs(rules): merged before the window", "state": "MERGED", "merged_at": "2026-11-05T23:00:00Z"},
    {"number": 1180, "title": "fix(x): a script only", "state": "MERGED", "merged_at": "2026-11-06T19:00:00Z"},
    {"number": 1179, "title": "docs(skills): comms-standard covers answers in chat", "state": "MERGED", "merged_at": "2026-11-06T18:00:00Z"}]'
  ss_answer prs.git.example.test_o_.dotfiles-private.out '[
    {"number": 507, "title": "docs(rules): answer system questions from its instruments", "state": "MERGED", "merged_at": "2026-11-06T17:29:17Z"}]'
  # GitHub: `gh api graphql` answers each pN alias from $GH_FIX/<N>.files (a JSON array of paths;
  # $GH_FIX/<N>.total overrides the count), `gh pr diff <n>` prints $GH_FIX/<n>.diff.
  printf '["%s", "%s"]\n' .claude/skills/messaging/comms-standard/SKILL.md .local/bin/usage-cleanup > "$GH_FIX/1179.files"
  printf '["%s"]\n' .local/bin/x > "$GH_FIX/1180.files"
  printf '["%s"]\n' CLAUDE.md > "$GH_FIX/1100.files"
  gh_script <<'EOF2'
echo "$*" >> "$GH_FIX/calls"
case "$1 $2" in
  "api graphql")
    [ ! -e "$GH_FIX/graphql.bad" ] || { echo "rate limit exceeded"; exit 0; }
    [ ! -e "$GH_FIX/graphql.null" ] || { echo '{"data":{"repository":{"p1179":null}},"errors":[{"message":"x"}]}'; exit 0; }
    q=""; for a in "$@"; do case "$a" in query=*) q="${a#query=}" ;; esac; done
    for n in $(grep -o 'p[0-9]*: pullRequest' <<<"$q" | tr -dc '0-9\n'); do
      jq -n --arg n "$n" --argjson f "$(cat "$GH_FIX/$n.files")" --argjson t "$(cat "$GH_FIX/$n.total" 2>/dev/null || echo null)" \
        '{("p" + $n): {number: ($n | tonumber), files: {totalCount: ($t // ($f | length)), nodes: [$f[] | {path: .}]}}}'
    done | jq -s '{data: {repository: add}}' ;;
  "pr diff") cat "$GH_FIX/$3.diff" ;;
  *) exit 9 ;;
esac
EOF2
  # Forgejo: curl answers .../pulls/<n>.diff from $GH_FIX/<n>.diff, else Forgejo's 404.
  cat > "$SO_CURL" <<'EOF2'
#!/usr/bin/env bash
cat > /dev/null
url=${*: -1}
printf '%s\n' "$url" >> "$GH_FIX/curl.log"
n=${url##*/pulls/}; n=${n%.diff}
[ -f "$GH_FIX/$n.diff" ] && [[ "$url" == https://git.example.test/api/v1/repos/o/.dotfiles-private/pulls/*.diff ]] || { echo 'Not Found'; exit 22; }
cat "$GH_FIX/$n.diff"
EOF2
  chmod +x "$SO_CURL"
  cat > "$GH_FIX/1179.diff" <<'EOF'
diff --git a/.claude/skills/messaging/comms-standard/SKILL.md b/.claude/skills/messaging/comms-standard/SKILL.md
index 1111111..2222222 100644
--- a/.claude/skills/messaging/comms-standard/SKILL.md
+++ b/.claude/skills/messaging/comms-standard/SKILL.md
@@ -1,3 +1,3 @@
-reviewed: "2026-11-01"
+reviewed: "2026-11-05"
@@ -74,2 +74,4 @@
 **UI text** (agent-web, the hub TUI, trader, any page the human reads):
+
+- Use the system's own names (shepherd, dispatch, lane, pace, queue item, pass) without defining them, and never explain how a piece of the system works unless asked.
diff --git a/.local/bin/usage-cleanup b/.local/bin/usage-cleanup
index 3333333..4444444 100755
--- a/.local/bin/usage-cleanup
+++ b/.local/bin/usage-cleanup
@@ -1,1 +1,1 @@
-echo old
+echo new never shown
EOF
  cat > "$GH_FIX/507.diff" <<'EOF'
diff --git a/.claude/CLAUDE.md b/.claude/CLAUDE.md
index 5555555..6666666 100644
--- a/.claude/CLAUDE.md
+++ b/.claude/CLAUDE.md
@@ -56,1 +56,1 @@
-- Answer from the instrument that table names.
+- Answer from the instrument that table names: the answer is what changed since, why, and the lever you would pull.
diff --git a/.config/opencode/AGENTS.md b/.config/opencode/AGENTS.md
index 7777777..8888888 100644
--- a/.config/opencode/AGENTS.md
+++ b/.config/opencode/AGENTS.md
@@ -30,1 +30,1 @@
+- Answer from the instrument that table names: the answer is what changed since, why, and the lever you would pull.
EOF
}

@test "rules --changed: each rule line a merged PR added or removed, from both config repos" {
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_success
  t=$'\t'
  assert_line --index 0 "dotfiles${t}1179${t}docs(skills): comms-standard covers answers in chat${t}.claude/skills/messaging/comms-standard/SKILL.md${t}+${t}- Use the system's own names (shepherd, dispatch, lane, pace, queue item, pass) without defining them, and never explain how a piece of the system works unless asked."
  assert_line --index 1 "dotfiles-private${t}507${t}docs(rules): answer system questions from its instruments${t}.claude/CLAUDE.md${t}-${t}- Answer from the instrument that table names."
  assert_line --index 2 "dotfiles-private${t}507${t}docs(rules): answer system questions from its instruments${t}.claude/CLAUDE.md${t}+${t}- Answer from the instrument that table names: the answer is what changed since, why, and the lever you would pull."
  [ "${#lines[@]}" -eq 3 ]
}

@test "negative control: a script, a generated copy, a frontmatter date and a PR before the window list nothing" {
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  refute_output --partial "never shown"
  refute_output --partial "opencode"
  refute_output --partial "reviewed:"
  refute_output --partial "1100"
  run grep -c 'pr diff 1180' "$GH_FIX/calls"
  assert_output 0
}

@test "rules --changed takes epoch seconds and reads each repo's merged PRs from the store under its forge's key" {
  run "$SUBJECT" rules --changed "$(date -u -d 2026-11-06T00:00:00Z +%s)"
  assert_success
  run grep -cx 'schedules-sync prs o/.dotfiles --state merged --since 2026-11-06T00:00:00Z' "$SS_FIXTURE/calls.log"
  assert_output 1
  run grep -cx 'schedules-sync prs git.example.test/o/.dotfiles-private --state merged --since 2026-11-06T00:00:00Z' "$SS_FIXTURE/calls.log"
  assert_output 1
  # each store is refreshed before it is read, so a merge since the last pass is in the window
  run grep -x -A1 'schedules-sync sync-prs --wait o/.dotfiles' "$SS_FIXTURE/calls.log"
  assert_line --index 1 'schedules-sync prs o/.dotfiles --state merged --since 2026-11-06T00:00:00Z'
  # negative control: the private repo's GitHub mirror holds no PRs, so it is never asked, and gh never lists PRs
  run grep -c 'prs o/.dotfiles-private' "$SS_FIXTURE/calls.log"
  assert_output 0
  run grep -c '^pr list' "$GH_FIX/calls"
  assert_output 0
}

@test "rules --changed fails, never lists nothing, when the PR store cannot answer" {
  ss_answer prs.rc 1
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_failure
  assert_output --partial "the PR store cannot answer for o/.dotfiles"
}

@test "rules --changed fails, never lists nothing, when a Forgejo diff cannot be read" {
  rm "$GH_FIX/507.diff"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_failure
  assert_output --partial "the diff of git.example.test/o/.dotfiles-private#507 could not be read"
}

@test "rules --changed rejects a time it cannot read" {
  run "$SUBJECT" rules --changed yesterdayish
  assert_failure 2
  assert_output --partial "not a time"
}

@test "a PR with 100 files is read whole, and a rename into a nested standards file is listed" {
  # GitHub lists only a PR's first 100 files, so this one's file list shows no rule file at all.
  ss_answer prs.o_.dotfiles.out "$(jq -c '. + [{number: 1181, title: "chore: a sweep", state: "MERGED", merged_at: "2026-11-06T20:00:00Z"}]' "$SS_FIXTURE/ss.prs.o_.dotfiles.out")"
  jq -n '[range(100) | "x/\(.)"]' > "$GH_FIX/1181.files"
  echo 140 > "$GH_FIX/1181.total"
  cat > "$GH_FIX/1181.diff" <<'DIFF'
diff --git a/docs/notes.md b/docs/agent/standards.md
similarity index 90%
rename from docs/notes.md
rename to docs/agent/standards.md
@@ -1,1 +1,1 @@
+1. A rule moved into the standards file.
DIFF
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_success
  assert_output --partial $'1181\tchore: a sweep\tdocs/agent/standards.md\t+\t1. A rule moved into the standards file.'
}

@test "the files of a day's merged PRs are read in one GraphQL call per RULES_CHANGED_BATCH" {
  RULES_CHANGED_BATCH=1 run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_success
  run grep -c '^api graphql' "$GH_FIX/calls"
  assert_output 2
  RULES_CHANGED_BATCH=50
  : > "$GH_FIX/calls"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  run grep -c '^api graphql' "$GH_FIX/calls"
  assert_output 1
}

@test "rules --changed fails when GitHub answers the file read with something that is not JSON" {
  : > "$GH_FIX/graphql.bad"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_failure
  assert_output --partial "the files of o/.dotfiles's merged PRs are not JSON"
}

@test "rules --changed fails when GitHub leaves a PR out of the file read, never drops it unseen" {
  : > "$GH_FIX/graphql.null"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_failure
  assert_output --partial "GitHub left one out"
}

@test "a Forgejo repo with no merge in the window needs no token" {
  ss_answer prs.git.example.test_o_.dotfiles-private.out '[]'
  unset FORGEJO_TOKEN
  export SO_FORGEJO_ENTRY=no-such-entry PATH="$SANDBOX/bin:/usr/bin:/bin"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_success
  refute_output --partial "dotfiles-private"
  # negative control: with its merge back, the same missing token fails the run
  ss_answer prs.git.example.test_o_.dotfiles-private.out "$(jq -nc '[{number: 507, title: "t", state: "MERGED", merged_at: "2026-11-06T12:00:00Z"}]')"
  run "$SUBJECT" rules --changed 2026-11-06T00:00:00Z
  assert_failure
  assert_output --partial "git.example.test/o/.dotfiles-private unread"
}
