#!/usr/bin/env bats
# agent-land: the protected-file gate: the human's own yes on a file the list names, and a second agent's pass on one the ask policy's Second review list names.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# protected_change <old> <new>: the item cap, and a git whose read of the protected change (yes.rs DIFF, by path from
# the repo's top) prints slots: <old> -> <new>; no words, no change
protected_change() {
  [ -e "$SANDBOX/bin/git.land" ] || { item cap; mv "$SANDBOX/bin/git" "$SANDBOX/bin/git.land"; }
  : >"$NOTES_FIXTURE/protected.diff"
  [ $# -eq 0 ] || printf '%s\n' ":100644 100644 blob$1 blob$2 M s" '' 'diff --git a/s b/s' '@@ -1 +1 @@' "-slots: $1" "+slots: $2" >"$NOTES_FIXTURE/protected.diff"
  cat >"$SANDBOX/bin/git" <<'EOF'
#!/usr/bin/env bash
case "$*" in
*' --raw '*' :(top,literal)'*) cat "$NOTES_FIXTURE/protected.diff" ;;
'diff --name-only -z --no-renames --no-relative --ignore-submodules=none origin/main...HEAD') tr '\n' '\0' <"$NOTES_FIXTURE/files" ;;
*) exec "$0.land" "$@" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/git"
}

# the asks a landing posted, one path a line, and an answer written to one as agent-ask records it
asks() { find "$AGENT_ASK_ROOT" -mindepth 2 -name '*.md' 2>/dev/null | sort; }
ask_count() { asks | wc -l; }
ask_answer() { sed -i -E '/^(status|answer|answered_by): ?/d' "$1"; printf 'status: answered\nanswer: %s\nanswered_by: %s\n' "$2" "$3" >>"$1"; }

@test "protected: a PR changing a protected file asks the human once and merges only on their yes" {
  local ask
  protected_change 46 19
  printf '%s\n' README.md apps/actions-runner-controller/repo-scale-sets.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'which only the human may approve: posted ask '
  assert_equal "$(ask_count)" 1
  ask=$(asks)
  run cat "$ask"
  assert_line 'question: Merge o/r#42, which changes the protected file repo-scale-sets.yaml?'
  assert_line 'kind: approval'
  assert_output --partial '-slots: 46 ; +slots: 19'

  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial "ask $(basename "$ask" .md) is waiting on them"
  assert_equal "$(ask_count)" 1
  assert_equal "$(merges)" 0

  ask_answer "$ask" approve human
  run "$LAND" 42 --item cap
  assert_success
  assert_line "protected: #42 changes apps/actions-runner-controller/repo-scale-sets.yaml, and the human approved it (ask $(basename "$ask" .md))"
  assert_equal "$(merges)" 1
}

@test "protected: a judge's yes is no yes, and the human's hold refuses" {
  local ask
  protected_change 46 19
  echo .config/agent-ask/protected-files.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  ask=$(asks)
  ask_answer "$ask" approve judge
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  assert_equal "$(ask_count)" 2
  ask_answer "$ask" hold human
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial "with \"hold\", so it does not merge unless they change that answer (agent-ask answer $(basename "$ask" .md) approve) and this landing is run again"
  # Dispatch starts no lander on it again (fleet-dispatch human_merges_pr).
  assert_equal "$(agent-queue show cap --json | jq -r .pr_owner)" human
  assert_equal "$(merges)" 0
  # The hold changed to a yes: the next run merges, and the item is dispatch's again.
  ask_answer "$ask" approve human
  run "$LAND" 42 --item cap
  assert_success
  assert_equal "$(agent-queue show cap --json | jq -r '.pr_owner // ""')" ''
  assert_equal "$(merges)" 1
}

@test "protected: a yes covers the content it showed, never an edited one" {
  protected_change 46 19
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  ask_answer "$(asks)" approve human
  protected_change 46 5
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  assert_equal "$(merges)" 0
  protected_change 46 19
  run "$LAND" 42 --item cap
  assert_success
  assert_equal "$(merges)" 1
}

@test "protected: an edited change drops the PR's old open ask and posts the new one, in one session" {
  protected_change 46 19
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  export CLAUDE_CODE_SESSION_ID=sid-p
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  protected_change 46 5
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  assert_equal "$(ask_count)" 2
  assert_equal "$(asks | xargs -d '\n' grep -h '^status:' | sort | paste -sd' ')" 'status: cancelled status: pending'
  # The protected edit gone, the ask left for it would approve nothing.
  echo README.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_success
  assert_equal "$(asks | xargs -d '\n' grep -h '^status:' | sort -u)" 'status: cancelled'
}

@test "protected: each file that sizes CI or checks its size asks alone, and the CI inventory alone does not" {
  local f
  protected_change 46 19
  gate() { "$LAND" store protected-gate --pr 42 --pr-ref o/r#42 --base main --remote origin --item cap --list "$REPO_ROOT/.config/agent-ask/protected-files.md"; }
  for f in apps/actions-runner-controller/{big-job-room/deployment.yaml,listener-values.yaml} scripts/ci/{check-scale-set-sizes,render-ci-topology}.py; do
    printf '%s\n' ansible/inventory.yml "$f" >"$NOTES_FIXTURE/files"
    run gate
    assert_failure 3
    assert_output --partial "#42 changes $f, which only the human may approve"
  done
  # A cut made in the inventory is refused by the size check in home-config's CI, so an ordinary host edit lands unasked.
  echo ansible/inventory.yml >"$NOTES_FIXTURE/files"
  run gate
  assert_success
  assert_output 'protected: no protected file changed'
}

@test "protected: a file on the Second review list posts no ask and merges only on a second agent's pass" {
  protected_change 46 19
  printf '%s\n' README.md .config/agentctl/factory/factory.json >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 5
  assert_line 'protected: no protected file changed'
  assert_output --partial 'the diff touches .config/agentctl/factory/factory.json, a Second review name in'
  assert_equal "$(ask_count)" 0
  assert_equal "$(merges)" 0
}

@test "protected: the human's yes does not stand in for a second agent on the PR's other files" {
  protected_change 46 19
  printf '%s\n' apps/actions-runner-controller/org-pool/heavy/kustomization.yaml .local/lib/judge.sh >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  ask_answer "$(asks)" approve human
  run "$LAND" 42 --item cap
  assert_failure 5
  assert_output --partial 'the human approved it'
  assert_output --partial 'review (it is critical work: the diff touches .local/lib/judge.sh'
  assert_equal "$(merges)" 0
}

@test "protected: a PR whose file list is past one argument's limit still lands, and a protected file at its end still asks" {
  protected_change 46 19
  seq -f 'docs/a-long-enough-directory-name/another-long-directory-name/page-%05g.md' 2500 >"$NOTES_FIXTURE/files"
  [ "$(stat -c %s "$NOTES_FIXTURE/files")" -gt 131072 ]
  echo apps/actions-runner-controller/priorityclass.yaml >>"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'posted ask '
  sed -i '$d' "$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_success
  assert_line 'protected: no protected file changed'
  assert_equal "$(merges)" 1
}

@test "protected: a change only one of several merge bases shows is refused, and a hidden submodule and a file name that is not UTF-8 are read" {
  local git r list="$REPO_ROOT/.config/agent-ask/protected-files.md" f=apps/actions-runner-controller/repo-scale-sets.yaml b x y
  git=$(PATH="${PATH#"$SANDBOX/bin:"}" command -v git)
  r=$BATS_TEST_TMPDIR/criss
  g() { "$git" -C "$r" -c user.name=t -c user.email=t@t -c protocol.file.allow=always "$@"; }
  gate() { (cd "$r" && PATH="${PATH#"$SANDBOX/bin:"}" "$LAND" store protected-gate --pr 7 --repo o/r --pr-ref o/r#7 --remote origin --base main --item cap --project dotfiles --list "$list"); }
  "$git" init -q -b main "$r"; mkdir -p "$r/${f%/*}"
  echo 'slots: 46' >"$r/$f"; g add .; g commit -qm base; b=$(g rev-parse HEAD)
  # x changes the file and y does not; each side merges both, and main's merge keeps the old file.
  echo 'slots: 19' >"$r/$f"; g commit -qam x; x=$(g rev-parse HEAD)
  g checkout -q --detach "$b"; echo y >"$r/y"; g add .; g commit -qm y; y=$(g rev-parse HEAD)
  g merge -q --no-commit "$x"; g checkout -q "$b" -- "$f"; g commit -qm main; g update-ref refs/remotes/origin/main HEAD
  g checkout -q --detach "$x"; g merge -q --no-edit "$y"
  run g merge-base --all origin/main HEAD; assert_equal "${#lines[@]}" 2
  run gate
  assert_failure
  assert_output --partial "several merge bases"
  assert_output --partial "changes the protected file $f"
  # An ordinary branch of one merge base passes.
  g checkout -q --detach origin/main; echo z >"$r/z"; g add .; g commit -qm z
  run gate; assert_success; assert_output 'protected: no protected file changed'
  # A submodule its own .gitmodules hides is still a changed path, and a name the ask cannot carry is refused.
  "$git" clone -q "$r" "$BATS_TEST_TMPDIR/sub"
  g submodule add -q "$BATS_TEST_TMPDIR/sub" apps/actions-runner-controller/repo-scale-sets.yaml.d
  g config -f .gitmodules submodule.apps/actions-runner-controller/repo-scale-sets.yaml.d.ignore all
  g add .gitmodules; g commit -qm sub; g update-ref refs/remotes/origin/main HEAD
  g -C "$r/apps/actions-runner-controller/repo-scale-sets.yaml.d" commit -q --allow-empty -m moved
  g add -f apps/actions-runner-controller/repo-scale-sets.yaml.d; g commit -qm bump
  run gate; assert_failure; assert_output --partial 'changes apps/actions-runner-controller/repo-scale-sets.yaml.d, which only the human may approve'
  g update-ref refs/remotes/origin/main HEAD
  echo a >"$r/$f"$'.\xff'; g add .; g commit -qm odd
  run gate; assert_failure; assert_output --partial 'git did not print a change for each of those files'
}

@test "protected: a yes after a hold takes the human's stamp back off the item, and a legal-pr item keeps its own" {
  local ask
  protected_change 46 19
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  ask=$(asks)
  ask_answer "$ask" hold human
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_equal "$(agent-queue show cap --json | jq -r .pr_owner)" human
  ask_answer "$ask" approve human
  # The landing stops after the gate, so the item is left open for dispatch to land.
  gate() { "$LAND" store protected-gate --pr 42 --pr-ref o/r#42 --base main --remote origin --item cap --list "$REPO_ROOT/.config/agent-ask/protected-files.md"; }
  agent-queue set cap 'tags=legal-pr'
  run gate
  assert_success
  assert_equal "$(agent-queue show cap --json | jq -r .pr_owner)" human
  agent-queue set cap tags= 'held_prs=o/r#42'
  run gate
  assert_success
  assert_equal "$(agent-queue show cap --json | jq -r '.pr_owner // ""')" ''
  # So does a held PR that drops the protected edit, and never another PR of the item.
  ask_answer "$ask" hold human
  run gate
  assert_failure 3
  echo README.md >"$NOTES_FIXTURE/files"
  run "$LAND" store protected-gate --pr 43 --pr-ref o/r#43 --base main --remote origin --item cap --list "$REPO_ROOT/.config/agent-ask/protected-files.md"
  assert_success
  assert_equal "$(agent-queue show cap --json | jq -r .pr_owner)" human
  run gate
  assert_success
  assert_output 'protected: no protected file changed'
  assert_equal "$(agent-queue show cap --json | jq -r '.pr_owner // ""')" ''
}

@test "protected: a hold ends with the content it was for, and one PR's yes leaves another PR's hold on the item" {
  local ask a b held='.held_prs // ""'
  protected_change 46 19
  item cap
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  gate() { "$LAND" store protected-gate --pr "$1" --pr-ref "o/r#$1" --base main --remote origin --item cap --list "$REPO_ROOT/.config/agent-ask/protected-files.md"; }
  run gate 42
  assert_failure 3
  a=$(asks)
  run gate 43
  assert_failure 3
  b=$(asks | grep -vxF "$a")
  ask_answer "$a" hold human
  ask_answer "$b" hold human
  run gate 42
  assert_failure 3
  run gate 43
  assert_failure 3
  assert_equal "$(agent-queue show cap --json | jq -r "$held")" 'o/r#42 o/r#43'
  ask_answer "$a" approve human
  run gate 42
  assert_success
  assert_equal "$(agent-queue show cap --json | jq -r "$held, .pr_owner" | paste -sd' ')" 'o/r#43 human'
  # New content: the no was to the old one, so a yes to the new ask starts a lander at once.
  protected_change 46 5
  run gate 43
  assert_failure 3
  assert_output --partial 'posted ask '
  assert_equal "$(agent-queue show cap --json | jq -r "$held, (.pr_owner // \"\")" | paste -sd' ')" ' '
}

@test "protected: a session that holds another open ask is told to leave it and land again, not to fold the two" {
  local mine
  protected_change 46 19
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  export CLAUDE_CODE_SESSION_ID=sid-p
  mine=$(agent-ask post --project "$(agent-queue show cap --json | jq -r .project)" --options 'red=a red panel|blue=a blue panel' -- 'Which colour should the panel be?')
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial "it holds $mine: \"Which colour should the panel be?\". Leave that ask as it is and run this landing again once it is answered"
  refute_output --partial 'Fold this decision'
  assert_equal "$(ask_count)" 1
  assert_equal "$(merges)" 0
}

@test "protected: with the real git, a path it quotes and its colour and prefix settings neither hide a line nor stretch a yes" {
  local d=actions-runner-controller/org-pool odd=$'p\303\266ol.yaml' ask
  item cap
  rm "$SANDBOX/bin/git"
  git init -q -b main "$SANDBOX/real"
  cd "$SANDBOX/real"
  git config user.name t
  git config user.email t@example.invalid
  git config color.ui always
  git config color.diff always
  git config diff.noprefix true
  mkdir -p "$d"
  slots() { printf 'slots: %s\n' "$2" >"$d/$1"; git add "$d"; git commit -q -m "$1 $2"; }
  slots a.yaml 46
  slots "$odd" 8
  git update-ref refs/remotes/origin/main HEAD
  slots a.yaml 19
  slots "$odd" 4
  gate() { "$LAND" store protected-gate --pr 42 --pr-ref o/r#42 --base main --remote origin --item cap --list "$REPO_ROOT/.config/agent-ask/protected-files.md"; }
  run gate
  assert_failure 3
  assert_output --partial 'posted ask '
  ask=$(asks)
  run cat "$ask"
  assert_output --partial "[$d/a.yaml] ; -slots: 46 ; +slots: 19 ; [$d/p\u{f6}ol.yaml] ; -slots: 8 ; +slots: 4."
  ask_answer "$ask" approve human
  run gate
  assert_success
  assert_output --partial 'the human approved it'
  slots "$odd" 1
  run gate
  assert_failure 3
  assert_output --partial 'posted ask '
}

@test "protected: a change it cannot read, or an ask it cannot post, merges nothing" {
  protected_change
  echo apps/actions-runner-controller/priorityclass.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'protected-gate failed'
  assert_output --partial 'git did not print a change for each of those files'
  protected_change 46 19
  rm -rf "$AGENT_ASK_ROOT"; : >"$AGENT_ASK_ROOT"
  run "$LAND" 42 --item cap
  assert_failure 1
  assert_output --partial 'protected-gate failed'
  assert_output --partial 'the ask could not be posted'
  # The gate's own faults go on the record; a wait on the human does not.
  run grep -c -- '--action land-failed' "$LOG"
  assert_output 2
  assert_equal "$(merges)" 0
}
