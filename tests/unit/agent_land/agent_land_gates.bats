#!/usr/bin/env bats
# agent-land: the pre-merge gates: a red watch item, the validate review by the factory's land rules (verdict, status, tier 3 share, workflow PRs) and hold scopes.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

@test "a red watch item cannot close ok while its watch's probe still trips; re-running once it clears closes it (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "TRIP: spend still over limit"
exit "$rc"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-spend
  assert_failure 1
  assert_output --partial "item failed: watch spend did not read OK on resolve (exit 1): TRIP: spend still over limit; #42 is merged and only its record is left: re-run agent-land 42 --item red-spend to finish it"
  # The PR merged and was recorded on the item, but the item and its board row stayed open.
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .pr, .merged] | join("|")' <<<"$output")" 'running|o/r#42|fedcba9876543210fedcba9876543210fedcba98'
  [ "$(grep -c '^notes.*done' "$LOG")" -eq 0 ]
  # The probe ran after autopull.
  [ "$(grep -n 'dotfiles-autopull' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'watch-companion-loop resolve spend --pr o/r#42' "$LOG" | cut -d: -f1)" ]

  # Once the probe clears, re-running agent-land finishes closing the item and its board row.
  printf '0\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch: spend OK'
  assert_line --partial 'board: closed "ship red"'
  assert_line 'landed #42'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item routed to its owner lands while the watch trips, and its PR still resolves the watch (ar-5414)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
# the quarantine read (no quarantine here) is no probe, so it is not logged
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
echo "TRIP: spend still over limit"
exit 1
EOF
  cat >"$SANDBOX/bin/fleet-triage" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "triage --route" ] || exit 2
printf '%s\towned:ar-1\t-\t\n' "$3"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop" "$SANDBOX/bin/fleet-triage"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch spend routes to owned:ar-1, so its close is not probed'
  assert_line 'landed #42'
  # The merge is recorded as the fix watermark, and nothing else probes the watch.
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 1 ]
  grep -q '^watch-companion-loop resolve spend --pr o/r#42$' "$LOG"
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red alert item that took over a watch's cause resolves that watch with its PR; one still tripping lands with a line (ar-9891)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "TRIP: free-mistral-large FAIL"
exit "$rc"
EOF
  cat >"$SANDBOX/bin/fleet-triage" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "triage --causes" ] || exit 2
printf 'red alert cause:d7a6\tcheck(alert): LiteLLMUpstreamUnhealthy m firing\n'
printf 'red watch cause:957b\tcheck(watch): free-routes tripped since 2026-12-15\n'
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop" "$SANDBOX/bin/fleet-triage"

  for s in red-up red-up2; do
    cat >"$AGENT_QUEUE_DIR/running/20261103-100000-$s.md" <<EOF
slug: $s
project: dotfiles
mode: oneshot
priority: high
from: fleet-bench
agent: claude
tags: red alert cause:d7a6 cause:957b
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(alert): LiteLLMUpstreamUnhealthy m firing since 2026-12-15
EOF
  done

  run "$LAND" 42 --item red-up
  assert_success
  assert_line 'watch: free-routes OK (a red this item took over)'
  assert_line 'landed #42'
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 1 ]
  grep -q '^watch-companion-loop resolve free-routes --pr o/r#42$' "$LOG"

  # Still tripping, the taken watch is triage's to retry: the item's own red decides its close.
  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-up2
  assert_success
  assert_line --partial 'watch free-routes did not read OK on resolve (exit 1): TRIP: free-mistral-large FAIL (a red this item took over, left to triage)'
  assert_line 'landed #42'
  run agent-queue show red-up2 --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'

  # An owner that is no red item, handed one cause (fix-red section 6: another project's work), resolves it too.
  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-fix-route.md" <<'EOF'
slug: fix-route
project: dotfiles
mode: oneshot
priority: normal
from: fleet-bench
agent: claude
tags: cause:957b
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
fix: drop the retired route
EOF
  printf '0\n' >"$NOTES_FIXTURE/watch.rc"
  : >"$LOG"
  run "$LAND" 42 --item fix-route
  assert_success
  assert_line 'watch: free-routes OK (a red this item took over)'
  grep -q '^watch-companion-loop resolve free-routes --pr o/r#42$' "$LOG"
}

@test "an item adopt-prs filed rechecks the stranded-PR and blocked-PR watches once its PR merges; one still tripping lands with a line (ar-9842, ar-9893)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "RED o/r#7 idle 30h, no item: other"
exit "$rc"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  for s in pr-o-r-42 pr-o-r-43; do
    cat >"$AGENT_QUEUE_DIR/running/20261103-100000-$s.md" <<EOF
slug: $s
project: dotfiles
mode: oneshot
priority: high
from: auto:adopt
agent: claude
tags: adopt
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
chore(review): land or close stranded PR o/r#42
EOF
  done

  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line "watch: pr-stranded OK (this adopted PR's watch)"
  assert_line "watch: pr-blocked OK (this adopted PR's watch)"
  assert_line 'landed #42'
  # A recheck, never a resolve: the merge is no fix of the watch.
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 2 ]
  grep -q '^watch-companion-loop recheck pr-stranded$' "$LOG"
  grep -q '^watch-companion-loop recheck pr-blocked$' "$LOG"

  # Another stranded PR keeps the watch red: the adopted item still closes ok.
  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item pr-o-r-43
  assert_success
  assert_line --partial "watch pr-stranded did not read OK on recheck (exit 1): RED o/r#7 idle 30h, no item: other (this adopted PR's watch, left to triage)"
  assert_line 'landed #42'
  run agent-queue show pr-o-r-43 --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item lands while its watch trips under a quarantine with an owner, and records it; with none it still refuses (ar-5973)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
[ "$1" != quarantined ] || { cat "$NOTES_FIXTURE/quarantined" 2>/dev/null; exit 0; }
echo "TRIP: spend still over limit"
exit 1
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  # No quarantine in force: the trip still refuses.
  run "$LAND" 42 --item red-spend
  assert_failure 1
  assert_output --partial 'item failed: watch spend did not read OK on resolve (exit 1)'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  # A quarantine under an owner: the item closes, and the line names the owner and expiry.
  printf 'spend\t2026-12-02T00:00:00-08:00\task:aRMp2v\tthe cap waits on the human\n' >"$NOTES_FIXTURE/quarantined"
  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch: spend still trips on resolve, quarantined under ask:aRMp2v until 2026-12-02T00:00:00-08:00, so its close is not probed'
  assert_line 'landed #42'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item with --partial skips the probe check once no earlier fix of its red stands unnamed, and a non-red item with check(watch) in its task skips it too (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
exit 1
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20
EOF

  # an earlier merged fix of the same watch: the comeback gate refuses a body that does not name it
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-11-02"
  sed -e 's/^slug: .*/slug: first/' -e 's/2026-11-03T/2026-11-01T/' -e 's|^---$|status: ok\npr: o/r#7\nmerged: abc1234\nfinished: 2026-11-02T10:00:00Z\n---|' \
    "$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" >"$AGENT_QUEUE_DIR/done/2026-11-02/20261101-100000-first.md"
  REDS_DAYS=36500 run "$LAND" 42 --item red-spend --partial
  assert_failure 1
  assert_output --partial 'comeback failed: this red came back: o/r#7 (first) fixed it, finished 2026-11-02T10:00:00Z'
  [ "$(grep -c 'pr merge' "$LOG")" -eq 0 ]
  rm "$AGENT_QUEUE_DIR/done/2026-11-02/20261101-100000-first.md"

  run "$LAND" 42 --item red-spend --partial
  assert_success
  assert_line 'comeback: no earlier merged fix of this red'
  [ "$(grep -c 'watch-companion-loop' "$LOG")" -eq 0 ]

  cat >"$AGENT_QUEUE_DIR/running/20261103-100001-non-red.md" <<'EOF'
slug: non-red
project: dotfiles
mode: oneshot
priority: low
from: human
agent: claude
tags: reddish
queued: 2026-11-03T10:00:01Z
started: 2026-11-03T10:00:01Z
---
check(watch): spend tripped since 2026-11-20
EOF

  run "$LAND" 42 --item non-red
  assert_success
  [ "$(grep -c 'watch-companion-loop' "$LOG")" -eq 0 ]
}

@test "a red watch item whose watch is unknown (exit 2) closes ok, while lock busy (exit 75) or a usage error (exit 2) refuses (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/watch.err" >&2 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-lock.md" <<'EOF'
slug: red-lock
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped
EOF

  printf '75\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-lock
  assert_failure 1
  assert_output --partial 'resolve spend could not take the lock (exit 75)'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  printf '2\n' >"$NOTES_FIXTURE/watch.rc"
  printf 'usage: watch-companion-loop {run|recheck NAME...}\n' >"$NOTES_FIXTURE/watch.err"
  run "$LAND" 42 --item red-lock
  assert_failure 1
  assert_output --partial 'watch-companion-loop resolve spend: usage: watch-companion-loop {run|recheck NAME...}'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  printf 'watch-companion-loop: no watch named spend\n' >"$NOTES_FIXTURE/watch.err"
  run "$LAND" 42 --item red-lock
  assert_success
  assert_line 'watch: spend not known here (exit 2), skipping probe check'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

# protected_change <old> <new>: the item cap, and a git whose read of the protected change (consent.rs DIFF, by path from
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
  for f in apps/actions-runner-controller/{big-job-room/room.py,listener-values.yaml} scripts/ci/{check-scale-set-sizes,render-ci-topology}.py apps/github-runner-exporter/deployment.yaml; do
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

@test "validate: a diff touching a Judge authority name does not merge; it queues one validate item and exits 5, and a re-run waits on it" {
  item crit
  printf '%s\n' README.md .local/lib/judge.sh >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'review (it is critical work: the diff touches .local/lib/judge.sh, a Judge authority name in'
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(merges)" 0
  run agent-queue show validate-crit-01234567 --json
  assert_success
  assert_equal "$(jq -r '"\(.state) \(.tags) \(.after) \(.from) \(.priority)"' <<<"$output")" 'queued validate crit auto:validate high'
  # It records the PR it reviews, which dispatch cuts its worktree from, and owns none (ar-7583).
  assert_equal "$(jq -r '"\(.review_pr)|\(.pr // "")"' <<<"$output")" 'o/r#42|'
  assert_equal "$(jq -r .task <<<"$output" | grep -c 'agent-land 42 --repo o/r --item crit')" 1
  # The author's item waits on the verdict in review, not running (ar-9051), and a re-run reads it there.
  run agent-queue show crit --json
  assert_equal "$(jq -r '"\(.state) \(.validate) \(.open_pr)"' <<<"$output")" 'review validate-crit-01234567 o/r#42'

  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'so it waits on validate-crit-01234567'
  assert_equal "$(merges)" 0
  assert_equal "$(ls "$AGENT_QUEUE_DIR"/*/*-validate-crit-* | wc -l)" 1
  assert_equal "$(agent-queue show crit --json | jq -r .state)" review
}

# ar-9051: exit 5 parks the author's item in review, and the pass's landing takes it from there to done.
@test "validate: exit 5 parks the author's item in review, and the landing after the validate item's pass lands it from review" {
  item crit
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-author AGENT_QUEUE_ITEM=crit run "$LAND" 42 --item crit
  assert_failure 5
  run agent-queue show crit --json
  assert_equal "$(jq -r '"\(.state) \(.validate) \(.sessions)"' <<<"$output")" 'review validate-crit-01234567 s-author'
  # Parked in review on its PR: pr: names it, so reap reads it with no hand edit (ar-10218).
  assert_equal "$(jq -r '"\(.pr) \(.open_pr)"' <<<"$output")" 'o/r#42 o/r#42'

  fm validate-crit-01234567 'sessions: s-validator'
  review_json success 'validate-crit-01234567: read the diff, tests green'
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit
  assert_success
  assert_line --partial 'validate: pass from validate-crit-01234567 on 01234567'
  assert_line 'landed #42'
  assert_equal "$(merges)" 1
  run agent-queue show crit --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr)"' <<<"$output")" 'done ok o/r#42'
}

@test "validate: a lander's exit 5 on another session's item leaves that item running" {
  item crit
  fm crit 'sessions: s-author'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-lander AGENT_QUEUE_ITEM=land-crit run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(agent-queue show crit --json | jq -r '"\(.state) \(.validate)"')" 'running validate-crit-01234567'
}

@test "validate: a Forgejo PR's validate item gets the Forgejo brief, carried from agent-land through fleet-dispatch validate --forgejo" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  item crit
  echo '[{"filename":"README.md"},{"filename":".local/lib/judge.sh"}]' >"$NOTES_FIXTURE/fj.files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  run agent-queue show validate-crit-01234567 --json
  assert_success
  jq -r .task <<<"$output" >"$SANDBOX/brief"
  run cat "$SANDBOX/brief"
  assert_output --partial 'This PR is on Forgejo (forgejo.example/o/r), not GitHub'
  refute_output --partial 'gh pr '
}

@test "validate: an item carrying out an ask the judge flagged human-only is critical whatever its diff" {
  item ext ask:a1
  mkdir -p "$AGENT_ASK_ROOT/dotfiles"
  printf 'id: a1\njudge_human_only: true\njudge_human_only_evidence: it sends mail to a customer\n' >"$AGENT_ASK_ROOT/dotfiles/a1.md"
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ext
  assert_failure 5
  assert_output --partial 'it carries out ask a1, which the judge flagged human-only: it sends mail to a customer'
  assert_equal "$(merges)" 0
  run agent-queue show validate-ext-01234567 --json
  assert_equal "$(jq -r .state <<<"$output")" queued
}

@test "validate: repo- and fleet-level work merges as before, with no validate item" {
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'validate: repo work, no second agent needed'
  assert_line 'landed #42'
  item rules
  printf 'CLAUDE.md\n' >"$NOTES_FIXTURE/files"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item rules
  assert_success
  assert_line 'validate: fleet work, no second agent needed'
  run bash -c "ls '$AGENT_QUEUE_DIR'/*/*-validate-* 2>/dev/null | wc -l"
  assert_output 0
}

@test "validate: a success review status on this head, from another agent's validate item, merges" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  review_json success 'validate-crit-01234567: read the diff, tests green'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_success
  assert_line --partial 'validate: pass from validate-crit-01234567 on 01234567 (it is critical work: the diff touches .local/lib/judge.sh'
  assert_line 'landed #42'
  assert_equal "$(merges)" 1
}

@test "validate: a non-worker session landing a critical PR by hand is not put on the item's sessions (ar-8585)" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  review_json success 'validate-crit-01234567: fine'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-coord run "$LAND" 42 --item crit
  assert_success
  run agent-queue show crit --json
  assert_equal "$(jq -r .sessions <<<"$output")" 's-author'
}

@test "validate: --verdict pass from the validate item's session posts the review status on HEAD, then lands" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff, tests green'
  assert_success
  assert_line 'validate: posted review pass on 01234567 for validate-crit-01234567'
  assert_line --partial 'validate: pass from validate-crit-01234567 on 01234567'
  assert_line 'landed #42'
  assert_equal "$(merges)" 1
  assert_equal "$(grep -c 'gh api repos/o/r/statuses/0123456789abcdef -X POST -f state=success -f context=review -f description=validate-crit-01234567: read the diff, tests green' "$LOG")" 1
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r .note <<<"$output")" 'read the diff, tests green'
}

# ar-8740: a split item (public plus private, two PRs) files one validate item per PR, and its one validate: field
# names the latest filed. Seen on have-we-finsiehdh-all-scalable-e-p3: each PR's run cancelled the other PR's live item.
@test "validate: a split item's run for one PR leaves the other PR's live validate item alone, files its own with --partial, and waits on it" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-89abcdef'
  # fm's sed takes the value between slashes, so the slash in a PR ref is escaped
  vitem validate-crit-89abcdef crit 'review_pr: o\/r#43'
  printf '%s\n' README.md .local/lib/judge.sh >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit --partial
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  refute_output --partial 'could not drop'
  # #43's live item is neither cancelled nor replaced; #42 got its own, whose brief lands it --partial.
  assert_equal "$(agent-queue show validate-crit-89abcdef --json | jq -r '"\(.state) \(.status // "")"')" 'running '
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r .review_pr <<<"$output")" 'o/r#42'
  assert_equal "$(jq -r .task <<<"$output" | grep -c 'agent-land 42 --repo o/r --item crit --partial --verdict')" 1
  # The validate: field names the latest filed; #42's re-run still finds its own by review_pr, not #43's.
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
  agent-queue set crit validate=validate-crit-89abcdef >/dev/null
  run "$LAND" 42 --item crit --partial
  assert_failure 5
  assert_output --partial 'so it waits on validate-crit-01234567'
  assert_equal "$(agent-queue show validate-crit-89abcdef --json | jq -r .state)" running
  assert_equal "$(ls "$AGENT_QUEUE_DIR"/*/*-validate-crit-* | wc -l)" 2
}

# NEGATIVE CONTROL for the above: a lone PR (no --partial) files the bare brief.
@test "validate: a PR run without --partial files a validate brief without it" {
  item crit
  printf '%s\n' README.md .local/lib/judge.sh >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r .task <<<"$output" | grep -c 'agent-land 42 --repo o/r --item crit --verdict')" 1
  assert_equal "$(jq -r .task <<<"$output" | grep -c -e ' --partial')" 0
}

@test "validate: --verdict from the validate item's session lands its PR when the item's validate: field names the other PR's item" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-89abcdef'
  vitem validate-crit-89abcdef crit 'review_pr: o\/r#43'
  vitem validate-crit-01234567 crit 'sessions: s-validator' 'review_pr: o\/r#42'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff, tests green'
  assert_success
  assert_line 'validate: posted review pass on 01234567 for validate-crit-01234567'
  assert_line --partial 'validate: pass from validate-crit-01234567 on 01234567'
  assert_equal "$(agent-queue show validate-crit-89abcdef --json | jq -r .state)" running
}

@test "validate: a long item's validate item is filed under the name its validate: records, and that session's pass lands it (ar-6952)" {
  local long=red-arc-org-light-no-data-the-home-healt v=validate-red-arc-org-lig-fd5f28-01234567
  item "$long"
  fm "$long" 'sessions: s-author'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item "$long"
  assert_failure 5
  assert_output --partial "queued $v"
  run agent-queue show "$long" --json
  assert_equal "$(jq -r .validate <<<"$output")" "$v"
  run agent-queue show "$v" --json
  assert_success
  assert_equal "$(jq -r .after <<<"$output")" "$long"
  fm "$v" 'sessions: s-validator'
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=$v run "$LAND" 42 --item "$long" --verdict pass --note 'read the diff'
  assert_success
  assert_line "validate: posted review pass on 01234567 for $v"
  assert_line 'landed #42'
  assert_equal "$(merges)" 1
}

# unqueued: a merge queue read of the PR (a fail verdict makes two) says neither queued nor set to auto-merge.
unqueued() {
  fake_sleep
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
[ "$1 $2" != 'api graphql' ] || { echo '{"data":{"repository":{"pullRequest":{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null}}}}'; exit 0; }
. "$NOTES_FIXTURE/gh.main"
EOF
}

@test "validate: --verdict fail posts a failure status, leaves the PR open and sends the author item back with the findings" {
  unqueued
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict fail --note 'judge_conf drops an empty override'
  assert_failure 1
  assert_output --partial 'validate failed: validate-crit-01234567 failed #42 on 01234567; #42 stays open and crit is back in the queue'
  assert_equal "$(merges)" 0
  assert_equal "$(jq -r '.[0] | "\(.state) \(.context) \(.description)"' "$NOTES_FIXTURE/review.json")" 'failure review validate-crit-01234567: judge_conf drops an empty override'
  run agent-queue show crit --json
  assert_equal "$(jq -r .state <<<"$output")" queued
  assert_equal "$(jq -r .note <<<"$output")" 'validation failed on #42 at 01234567 (validate-crit-01234567): judge_conf drops an empty override'
}

# ar-11516: ar-11167 and the item adopt-prs filed for its PR .dotfiles#6832 each had a validate fail at b8afbd92, and each
# fail sent its own author back, so the PR had two authors again.
@test "validate: --verdict fail on an adopted item sends the findings to the item that owns its PR, and only that one goes back" {
  unqueued
  mkdir -p "$AGENT_QUEUE_DIR/review"
  item pr-o-r-42 auto:adopt
  fm pr-o-r-42 'sessions: s-author' 'validate: validate-pr-o-r-42-01234567' 'pr: o\/r#42'
  mv "$AGENT_QUEUE_DIR"/running/*-pr-o-r-42.md "$AGENT_QUEUE_DIR/review/"
  item ar-1
  fm ar-1 'open_pr: o\/r#42'
  mv "$AGENT_QUEUE_DIR"/running/*-ar-1.md "$AGENT_QUEUE_DIR/review/"
  vitem validate-pr-o-r-42-01234567 pr-o-r-42 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-pr-o-r-42-01234567 run "$LAND" 42 --item pr-o-r-42 --verdict fail --note 'a stale cap'
  assert_failure 1
  assert_output --partial 'ar-1 is back in the queue with its findings (it owns #42 over pr-o-r-42, which stays as it is)'
  assert_equal "$(agent-queue show pr-o-r-42 --json | jq -r .state)" review
  run agent-queue show ar-1 --json
  assert_equal "$(jq -r .state <<<"$output")" queued
  assert_equal "$(jq -r .note <<<"$output")" 'validation failed on #42 at 01234567 (validate-pr-o-r-42-01234567): a stale cap'
}

@test "validate: a requeued item whose validate: names the old head's item is pointed at the new head's, and its verdict posts (ar-8632)" {
  unqueued
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-old'
  mkdir -p "$AGENT_QUEUE_DIR/done"
  mv "$AGENT_QUEUE_DIR"/running/*-validate-crit-aaaaaaaa.md "$AGENT_QUEUE_DIR/done/"
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict fail --note 'a stale cap'
  assert_failure 1
  assert_output --partial "validate: crit's validate: named validate-crit-aaaaaaaa, now validate-crit-01234567"
  assert_output --partial 'validate failed: validate-crit-01234567 failed #42 on 01234567'
  assert_equal "$(jq -r '.[0] | "\(.state) \(.description)"' "$NOTES_FIXTURE/review.json")" 'failure validate-crit-01234567: a stale cap'
  run agent-queue show crit --json
  assert_equal "$(jq -r '"\(.state) \(.validate)"' <<<"$output")" 'queued validate-crit-01234567'
}

@test "validate: a live validate item for an older head does not take validate: from the new head's (ar-8632)" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-old'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  touch "$NOTES_FIXTURE/head.foreign"
  CLAUDE_CODE_SESSION_ID=s-old AGENT_QUEUE_ITEM=validate-crit-aaaaaaaa run "$LAND" 42 --item crit --verdict fail --note old
  assert_failure 2
  assert_output --partial "--verdict comes from the session of crit's validate item (validate-crit-01234567)"
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
}

@test "validate: --verdict fail skips the landing-only gates: a plan with a skipped phase and an open sibling PR on the item (ar-8034)" {
  unqueued
  # NEGATIVE CONTROL: before ar-8034 the validate prompt's full flags failed twice on #4776: --plan refused a
  # "- [-]" phase line, and a sibling PR naming the item demanded --partial, so the fail verdict never posted.
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"Work.\nItem: crit\n"},{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: crit"}]' >"$NOTES_FIXTURE/search.json"
  local plan="$SANDBOX/crit-plan.md"
  printf '## Phases\n- [-] 1. first: deferred\n- [ ] 2. second\n' >"$plan"
  local env=(CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567)
  # The same PR with a pass verdict is still held to both gates; its status posts before the split refusal (ar-8229).
  run env "${env[@]}" "$LAND" 42 --item crit --plan "$plan" --phase "3. none" --verdict pass --note ok
  assert_failure
  assert_output --partial 'plan: 0 unchecked lines'
  run env "${env[@]}" "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_line 'validate: posted review pass on 01234567 for validate-crit-01234567'
  assert_output --partial 'o/p#43 is open and names crit'
  assert_equal "$(jq -r '.[0].state' "$NOTES_FIXTURE/review.json")" success
  run env "${env[@]}" "$LAND" 42 --item crit --plan "$plan" --phase "3. none" --verdict fail --note x --dry-run
  assert_success
  assert_output --partial 'nothing merges, and no plan, split or one-PR-per-repo gate runs'
  # A fail verdict posts, whatever the plan and the sibling say.
  run env "${env[@]}" "$LAND" 42 --item crit --plan "$plan" --phase "3. none" --verdict fail --note 'judge_conf drops an empty override'
  assert_failure 1
  assert_output --partial 'validate failed: validate-crit-01234567 failed #42 on 01234567'
  refute_output --partial 'is open and names'
  assert_equal "$(merges)" 0
  assert_equal "$(jq -r '.[0] | "\(.state) \(.context)"' "$NOTES_FIXTURE/review.json")" 'failure review'
  run agent-queue show crit --json
  assert_equal "$(jq -r .state <<<"$output")" queued
}

@test "validate: --verdict pass posts the review status while the item records another open PR, which settle_prior still waits on (ar-8229)" {
  # NEGATIVE CONTROL: before ar-8229 settle_prior died on the open code PR before the verdict gate ran, so the doc
  # PR got no review status (.dotfiles-private#246 beside open .dotfiles#4799, 2026-12-06).
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  agent-queue set crit pr=o/p#43 >/dev/null
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_failure 2
  assert_line 'validate: posted review pass on 01234567 for validate-crit-01234567'
  assert_output --partial 'queue item crit records o/p#43, which is OPEN: land it first'
  assert_equal "$(merges)" 0
  assert_equal "$(jq -r '.[0] | "\(.state) \(.context) \(.description)"' "$NOTES_FIXTURE/review.json")" 'success review validate-crit-01234567: read the diff'
}

@test "validate: a failure review status on this head refuses the merge" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  review_json failure 'validate-crit-01234567: judge_conf drops an empty override'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'validate-crit-01234567 failed #42 on 01234567 (judge_conf drops an empty override): a fix is a new head'
  assert_equal "$(merges)" 0
}

@test "validate: --verdict is refused from the wrong item, the author's session, no session, another head, or without --note" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  AGENT_QUEUE_ITEM=crit run "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_output --partial "--verdict comes from the session of crit's validate item (validate-crit-01234567), not crit"
  CLAUDE_CODE_SESSION_ID=s-author AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_output --partial 'session s-author also worked crit: the verdict must come from another agent'
  # no session id: validate gate could not tell the verdict's session from the author's
  CLAUDE_CODE_SESSION_ID='' AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_output --partial '--verdict needs CLAUDE_CODE_SESSION_ID'
  run "$LAND" 42 --item crit --verdict pass
  assert_failure 2
  assert_output --partial '--verdict takes pass or fail, with --note'
  run "$LAND" 42 --item crit --verdict maybe --note ok
  assert_failure 2
  run "$LAND" 42 --item crit --note ok
  assert_failure 2
  assert_output --partial '--note goes with --verdict'
  fm crit 'validate: validate-crit-aaaaaaaa'
  sed -i '0,/^validate: validate-crit-01234567$/{//d}' "$AGENT_QUEUE_DIR"/*/*-crit.md
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  # HEAD does not contain the reviewed head, so it is more than a merge of main into it
  touch "$NOTES_FIXTURE/head.foreign"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-aaaaaaaa run "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_output --partial 'validate-crit-aaaaaaaa reviews aaaaaaaa, but HEAD is 01234567, which is more than a merge of main into it'
  run grep -c 'statuses/.* -X POST' "$LOG"
  assert_output 0
  assert_equal "$(merges)" 0
}

@test "validate: a fail on an older head holds across git's own merge of main; a merge that resolved a conflict gets a new validate item" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  review_json failure 'validate-crit-aaaaaaaa: keep one slug rule'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  # HEAD 01234567 is aaaaaaaa plus one merge of main, which git made itself
  printf 'm1 aaaaaaaa b1\n' >"$NOTES_FIXTURE/merges.parents"
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'validate-crit-aaaaaaaa failed #42 on 01234567 (keep one slug rule): a fix is a new head'
  # the merge resolved a conflict: its tree is not git's own, so the fail does not hold and the head is reviewed again
  printf 'feedface\n' >"$NOTES_FIXTURE/merge.tree"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'merged main with changes of its own since aaaaaaaa, so a new validate item reviews it'
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(merges)" 0
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
}

@test "validate: a waiting review of an older head covers git's own merge of main; a merge that resolved a conflict replaces it (ar-11537)" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  # HEAD 01234567 is aaaaaaaa plus one merge of main, which git made itself: the review still covers it
  printf 'm1 aaaaaaaa b1\n' >"$NOTES_FIXTURE/merges.parents"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'so it waits on validate-crit-aaaaaaaa'
  # the merge resolved a conflict: code the waiting review never saw, so a new validate item reviews the head
  printf 'feedface\n' >"$NOTES_FIXTURE/merge.tree"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'merged main with changes of its own since aaaaaaaa, so a new validate item reviews it'
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(merges)" 0
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
  run agent-queue show validate-crit-aaaaaaaa --json
  assert_equal "$(jq -r '[.status, .cancel_as] | join(" ")' <<<"$output")" "cancelled duplicate"
}

@test "validate: a pass on an older head does not carry across a merge of main the author resolved by hand (ar-11515)" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  review_json success 'validate-crit-aaaaaaaa: read the diff'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  # HEAD 01234567 is aaaaaaaa plus one merge of main whose tree is not git's own: the author resolved it by hand
  printf 'm1 aaaaaaaa b1\n' >"$NOTES_FIXTURE/merges.parents"
  printf 'feedface\n' >"$NOTES_FIXTURE/merge.tree"
  # the reviewer's own --verdict on the old head is refused: HEAD is more than a merge of main into it
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-aaaaaaaa run "$LAND" 42 --item crit --verdict pass --note ok
  assert_failure 2
  assert_output --partial 'validate-crit-aaaaaaaa reviews aaaaaaaa, but HEAD is 01234567, which is more than a merge of main into it'
  # and agent-land does not carry the posted pass to it: a new validate item reviews the resolution
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'merged main with changes of its own since aaaaaaaa, so a new validate item reviews it'
  assert_output --partial 'queued validate-crit-01234567'
  refute_output --partial 'validate: pass from validate-crit-aaaaaaaa'
  assert_equal "$(merges)" 0
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
}

@test "validate: a --body-only fail clears on a body edit and a merge of main, with no hand-filed validate (ar-10980)" {
  unqueued
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  printf 'Item: crit\nThe merge note names moved_map.\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-aaaaaaaa run "$LAND" 42 --item crit --verdict fail --body-only --note 'reword the merge note'
  assert_failure 1
  assert_regex "$(jq -r '.[0].description' "$NOTES_FIXTURE/review.json")" '^validate-crit-aaaaaaaa: \[body [0-9a-f]{12}\] reword the merge note$'
  run agent-queue show crit --json
  assert_regex "$(jq -r .note <<<"$output")" '\(the PR body alone: edit it and re-run agent-land, no new head needed\)$'
  # the reviewer's session closes, and HEAD 01234567 is aaaaaaaa plus git's own merge of main
  run agent-queue move validate-crit-aaaaaaaa done --status ok --why 'review verdict posted'
  assert_success
  mv "$AGENT_QUEUE_DIR"/queued/*-crit.md "$AGENT_QUEUE_DIR/running/"
  printf 'm1 aaaaaaaa b1\n' >"$NOTES_FIXTURE/merges.parents"
  # the body still reads as judged, so the fail holds across the merge
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'reword the merge note): a fix is an edit of the PR body (or a new head)'
  printf 'Item: crit\nThe merge note names moved.map.\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial "validate: #42's body changed since validate-crit-aaaaaaaa failed it, so a new validate item reviews it"
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(merges)" 0
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
}

@test "validate: a body edit under a --body-only fail on this head drops its ruled item and files the review again (ar-10980)" {
  unqueued
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  printf 'Item: crit\nbefore\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict fail --body-only --note 'reword'
  assert_failure 1
  mv "$AGENT_QUEUE_DIR"/queued/*-crit.md "$AGENT_QUEUE_DIR/running/"
  printf 'Item: crit\nafter\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r '"\(.state) \(.verdict // "")"' <<<"$output")" 'queued '
  # the refiled review is live with no verdict: the next run waits on it
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'so it waits on validate-crit-01234567'
  assert_equal "$(merges)" 0
}

@test "validate: a body edit on an unchanged head files the review again under the slug its reviewer closed ok (ar-10980)" {
  unqueued
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  printf 'Item: crit\nbefore\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict fail --body-only --note 'reword'
  assert_failure 1
  run agent-queue move validate-crit-01234567 done --status ok --why 'review verdict posted'
  assert_success
  mv "$AGENT_QUEUE_DIR"/queued/*-crit.md "$AGENT_QUEUE_DIR/running/"
  printf 'Item: crit\nafter\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r '"\(.state) \(.verdict // "")"' <<<"$output")" 'queued '
  assert_equal "$(merges)" 0
}

@test "validate: --body-only goes with --verdict fail alone" {
  item crit
  run "$LAND" 42 --item crit --verdict pass --note ok --body-only
  assert_failure 2
  assert_output --partial '--body-only goes with --verdict fail'
}

@test "validate: a --verdict re-run after its own merge of main posts on the reviewed head and lands (ucp-4257)" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  # HEAD 01234567 holds aaaaaaaa plus only main's commits (rev-list counts 0 of its own)
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-aaaaaaaa run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_success
  assert_line 'validate: HEAD 01234567 only merged main into aaaaaaaa, so the verdict goes on aaaaaaaa'
  assert_line --partial 'validate: pass from validate-crit-aaaaaaaa'
  assert_line 'landed #42'
  assert_equal "$(merges)" 1
  # a commit of its own on top is a new head, which the verdict does not cover
  item crit2
  fm crit2 'sessions: s-author' 'validate: validate-crit2-aaaaaaaa'
  vitem validate-crit2-aaaaaaaa crit2 'sessions: s-validator'
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  printf '1\n' >"$NOTES_FIXTURE/behind"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit2-aaaaaaaa run "$LAND" 42 --item crit2 --verdict pass --note 'read the diff'
  assert_failure 2
  assert_output --partial 'validate-crit2-aaaaaaaa reviews aaaaaaaa, but HEAD is 01234567, which is more than a merge of main into it'
  assert_equal "$(merges)" 1
}

@test "validate: a missing status, one naming another item, one from the author's session or one no session gave fails closed" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'waits on validate-crit-01234567'
  review_json success 'validate-other-01234567: fine'
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'the review status on 01234567 names no validate-crit-01234567'
  review_json success 'validate-crit-01234567: fine'
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'validate-crit-01234567 posted a success status, but no session worked it'
  fm validate-crit-01234567 'sessions: s-author'
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'was worked by session s-author, which also worked crit: the verdict must come from another agent'
  touch "$NOTES_FIXTURE/status.fail"
  run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'could not read the review status on 01234567'
  assert_equal "$(merges)" 0
}

@test "validate: a PR carrying gate-guard's label waits on a second agent, whatever its work level" {
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  printf '{"labels":[{"name":"docs"},{"name":"gate-change"}]}\n' >"$NOTES_FIXTURE/labels.json"
  run "$LAND" 42 --item ship
  assert_failure 5
  assert_output --partial "#42 needs a second agent's review (the human's label says it loosens a gate: gate-change)"
  assert_output --partial 'queued validate-ship-01234567'
  assert_equal "$(merges)" 0
}

@test "validate: one tier-3 item in the land rule's sample waits on a fresh review; the rest land on their Review: line" {
  printf 'The change.\n\nReview: /code-review high, 2 findings fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  # cksum("review:sampled") % 10 == 0, cksum("review:prune") % 10 == 8
  ITEM_PROJECT=agent-runtime item sampled 'human'
  run "$LAND" 42 --item sampled
  assert_failure 5
  assert_output --partial "needs a second agent's review (a tier-3 item sampled for a fresh review, one in 10)"
  assert_equal "$(merges)" 0
  ITEM_PROJECT=agent-runtime item prune 'human'
  run "$LAND" 42 --item prune
  assert_success
  assert_line 'validate: repo work, no second agent needed'
  assert_equal "$(merges)" 1
}

@test "validate: the land rule's sample sets the share of tier-3 items sampled" {
  printf 'The change.\n\nReview: /code-review high, 2 findings fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  local top="$BATS_TEST_TMPDIR/agentctl"
  cp -r "$TESTS_DIR/fixtures/factory" "$top"
  jq '(.stages.land.to[] | select(.when.sample)).when.sample = 2' "$TESTS_DIR/fixtures/factory/factory/factory.json" >"$top/factory/factory.json"
  # cksum("review:prune") % 10 == 8, so it is not sampled at the base's 10 and is at 2
  ITEM_PROJECT=agent-runtime item prune 'human'
  AGENT_FACTORY_DIR="$top/factory" run "$LAND" 42 --item prune
  assert_failure 5
  assert_output --partial "a tier-3 item sampled for a fresh review, one in 2"
  assert_equal "$(merges)" 0
}

@test "validate: a pass on an older head does not count; the new head gets its own validate item" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-aaaaaaaa'
  vitem validate-crit-aaaaaaaa crit 'sessions: s-validator'
  review_json success 'validate-crit-aaaaaaaa: fine'
  touch "$NOTES_FIXTURE/head.foreign"
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  assert_equal "$(merges)" 0
  run agent-queue show crit --json
  assert_equal "$(jq -r .validate <<<"$output")" validate-crit-01234567
  # The older head's item is cancelled as a duplicate of the new one, so reap drops its row, never re-promotes it (ar-8161).
  run agent-queue show validate-crit-aaaaaaaa --json
  assert_equal "$(jq -r '[.status, .cancel_as] | join(" ")' <<<"$output")" "cancelled duplicate"
}

@test "files that cannot be read on an open PR refuse the merge (validate gate)" {
  touch "$NOTES_FIXTURE/files.fail"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "validate failed: could not read #42's changed files"
  assert_equal "$(merges)" 0
}

@test "validate: a validate item closed with no verdict (its session died) is filed again, not waited on" {
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit
  mkdir -p "$AGENT_QUEUE_DIR/done"
  mv "$AGENT_QUEUE_DIR"/running/*-validate-crit-01234567.md "$AGENT_QUEUE_DIR/done/"
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item crit
  assert_failure 5
  assert_output --partial 'queued validate-crit-01234567'
  run agent-queue show validate-crit-01234567 --json
  assert_equal "$(jq -r .state <<<"$output")" queued
  assert_equal "$(merges)" 0
}

@test "validate: the landing session is put on the author item first, so its own pass on the validate item never counts" {
  item crit
  fm crit 'validate: validate-crit-01234567'
  vitem validate-crit-01234567 crit 'sessions: s-hand'
  review_json success 'validate-crit-01234567: fine'
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  CLAUDE_CODE_SESSION_ID=s-hand AGENT_QUEUE_ITEM=crit run "$LAND" 42 --item crit
  assert_failure 1
  assert_output --partial 'was worked by session s-hand, which also worked crit'
  assert_equal "$(merges)" 0
}

# A workflow PR waits on a second agent, never the human: CI plumbing is not core work (the human,
# 2026-12-07); a line naming secrets or a write grant is the reviewer's to judge (ar-7206).
@test "a workflow PR waits on a second agent, not the human, whatever its lines name: exit 5, a validate item queued (ar-7206)" {
  item ship
  printf '%s\n' README.md .github/workflows/ci.yml .github/workflows/gate-guard.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_failure 5
  assert_output --partial "needs a second agent's review (it changes .github/workflows; check it for a leaked secret"
  assert_equal "$(merges)" 0
  run agent-queue show ship --json
  assert_equal "$(jq -r '.pr_owner // ""' <<<"$output")" ''
}

@test "a PR that changes no workflow file lands: .github/actions is not .github/workflows (ar-6896)" {
  item ship
  printf '%s\n' README.md .github/actions/x.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'landed #42'
}

# A hold's --scope locks a repo or path for every project's work, not only the rows its #hold/ tag is on:
# home-config #1333, a unity-core-playground row's work, changed a held path (2026-11-20, ar-4187).
@test "a PR whose changed files a hold's --scope covers fails before the checks, and lands once the hold grants its item (ar-4187)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  item ship
  printf '%s\n' README.md apps/gov/main.go >"$NOTES_FIXTURE/files"
  "$HOLD" set lock --kind resource --by coordinator --scope 'R:apps/gov,other' "the human locked the governor"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'agent-land: hold failed: held: lock since'
  assert_output --partial '(scope R:apps/gov covers apps/gov/main.go)'
  assert_output --partial 'Nothing merged: put ship behind it (agent-queue requeue ship --hold lock) and end the session'
  refute_output --partial 'agent-hold grant'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
  # Negative control: the same PR lands once the hold grants the item by a name grant-names gives it.
  "$HOLD" grant lock "$(agent-queue grant-names ship | cut -d' ' -f1)"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'landed #42'
}

# The land stage's one switch is its hold (the pipeline, stage_held land): no merge while it stands, but one it grants
# (plan lib-caller-sh-69-caller-hand-breezy-prism P3, ar-7247).
@test "the land hold stops every merge before the checks, and a grant to the item lets that one land (ar-7247)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  item ship
  "$HOLD" set land --kind resource --by coordinator "release freeze"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'agent-land: hold failed: land is held: land since'
  assert_output --partial 'by coordinator: release freeze. Nothing merged: put ship behind it (agent-queue requeue ship --hold land) and end the session'
  # NEGATIVE CONTROL: before plan P4 (no-rustling-anchor) this line sent the session to ask for a grant (hSxXoj).
  refute_output --partial 'grant land'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
  # Negative control: the same PR lands once the hold grants the item by a name grant-names gives it.
  "$HOLD" grant land "$(agent-queue grant-names ship | cut -d' ' -f1)"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'landed #42'
}

# The overlay gate can wait long for its turn to build, so the last hold read comes after it. Its one suite here
# sets the hold, as the human would during that wait.
@test "a land hold set while the overlay gate runs stops the merge (ar-11171)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds" HOLD="$REPO_ROOT/.local/bin/agent-hold"
  export AGENT_LAND_OVERLAY_REPO=o/r AGENT_LAND_OVERLAY_VENDOR="$REPO_ROOT/tests/vendor" AGENT_LAND_OVERLAY_PRIVATE
  mkdir -p "$SANDBOX/priv"
  AGENT_LAND_OVERLAY_PRIVATE=$(realpath "$SANDBOX/priv")
  printf '@test "sets the hold" {\n  "$HOLD" set land --kind resource --by coordinator "release freeze"\n}\n' >"$SANDBOX/hold.suite"
  mv "$SANDBOX/bin/git" "$SANDBOX/bin/git.stub"
  cat >"$SANDBOX/bin/git" <<'EOF'
#!/usr/bin/env bash
case "$*" in
  *'show '*:.github/workflows/queue-doc.yml) echo 'run: bats public/tests/unit/hold.bats'; exit 0 ;;   # read as git -C <checkout> show
  'clone '*/pub) mkdir -p "${*: -1}/tests/unit" && cp "$SANDBOX/hold.suite" "${*: -1}/tests/unit/hold.bats" ;;
esac
exec "$SANDBOX/bin/git.stub" "$@"
EOF
  chmod +x "$SANDBOX/bin/git"
  export SANDBOX
  item ship
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'overlay: the queue doc suites pass with #42'
  assert_output --partial 'agent-land: hold failed: land is held: land since'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a hold scoped to another repo or path costs no file read and does not stop a landing (ar-4187)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  item ship
  printf '%s\n' apps/govx/main.go >"$NOTES_FIXTURE/files"
  "$REPO_ROOT/.local/bin/agent-hold" set lock --kind resource --by coordinator --scope 'r:apps/gov,home-config' "locked"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'landed #42'
}

# An idle lander under a hold holds a dispatch slot and its area until someone notices, so the item's own session
# parks the item behind the refusing hold and exits 6; release wakes dispatch, which starts it again (plan
# plsea-look-at-all-composed-chipmunk P2, ar-9776).
@test "the item's own session refused by the land hold or a scoped hold requeues it behind that hold and exits 6; release frees it (ar-9776)" {
  # NEGATIVE CONTROL: before ar-9776 the hold gate failed exit 1 in the item's own session too, leaving it running.
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  ln -sf "$HOLD" "$SANDBOX/bin/agent-hold"   # agent-queue reads hold:<res> through the agent-hold beside it
  item ship
  "$HOLD" set land --kind resource --by coordinator "release freeze"
  # a hand session still fails, and the item stays running
  run "$LAND" 42 --item ship
  assert_failure 1
  [ -n "$(find "$AGENT_QUEUE_DIR/running" -name '*-ship.md')" ] || fail 'a hand landing moved the item'
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'the hold gate refused #42 while land since'
  assert_output --partial 'ship is requeued behind hold land with o/r#42 in open_pr:'
  assert_output --partial '(/wind-down, not auto)'
  run cat "$(find "$AGENT_QUEUE_DIR/queued" -name '*-ship.md')"
  assert_line 'tags: hold/land'
  assert_line 'open_pr: o/r#42'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
  run agent-queue next --json
  refute_output --partial '"slug":"ship"'
  run agent-queue show ship --json
  refute_output --partial 'check failed'
  "$HOLD" release land
  run agent-queue next --json
  assert_output --partial '"slug":"ship"'
}

@test "the item's own session refused by a hold whose --scope covers its files requeues it behind that hold (ar-9776)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  item ship
  printf '%s\n' README.md apps/gov/main.go >"$NOTES_FIXTURE/files"
  "$HOLD" set lock --kind resource --by coordinator --scope 'R:apps/gov,other' "the human locked the governor"
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'ship is requeued behind hold lock with o/r#42 in open_pr:'
  run cat "$(find "$AGENT_QUEUE_DIR/queued" -name '*-ship.md')"
  assert_line 'tags: hold/lock'
}

@test "a scoped hold granted to the item lets it land in its own session (ar-9776)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  item ship
  printf '%s\n' README.md apps/gov/main.go >"$NOTES_FIXTURE/files"
  "$HOLD" set lock --kind resource --by coordinator --scope 'R:apps/gov,other' "locked"
  "$HOLD" grant lock "$(agent-queue grant-names ship | cut -d' ' -f1)"
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'landed #42'
}
