#!/usr/bin/env bats
# A part of fleet_dispatch_policy.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 78 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "judge shares a capped batch across projects: each project's best row, then each one's next" {
  # the first call's prompt: the rows it leaves out are asked for again in a second one
  stub judge-stub '[ -e "$NOTES_FIXTURE/prompt" ] || printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"lane\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  DISPATCH_JUDGE_MAX=3 run judge '{"project":"p","stage":"prod","lane":"human","key":"p1","text":"- [ ] p1","prio":1}
{"project":"p","stage":"prod","lane":"human","key":"p2","text":"- [ ] p2","prio":1}
{"project":"p","stage":"prod","lane":"human","key":"p3","text":"- [ ] p3","prio":1}
{"project":"a","stage":"alpha","lane":"human","key":"a1","text":"- [ ] a1","prio":2}'
  assert_success
  # Rank alone would send p1, p2, p3 and never a1.
  assert_equal "$(grep -o '"key":"[a-z0-9]*"' "$NOTES_FIXTURE/prompt" | cut -d'"' -f4 | paste -sd, -)" 'p1,a1,p2'
}

@test "judge: a cleanup row goes first within a round, never ahead of it; a project with no cleanup row still gets its slot" {
  # the first call's prompt: the rows it leaves out are asked for again in a second one
  stub judge-stub '[ -e "$NOTES_FIXTURE/prompt" ] || printf "%s" "$2" > "$NOTES_FIXTURE/prompt"
    printf "%s\n" "{\"verdicts\":[{\"project\":\"p\",\"lane\":\"human\",\"key\":\"p1\",\"verdict\":\"skip\",\"rule\":\"unclear\"}]}"'
  DISPATCH_JUDGE_MAX=3 run judge '{"project":"p","stage":"prod","lane":"human","key":"p1","text":"- [ ] p1","prio":1,"cleanup":0}
{"project":"p","stage":"prod","lane":"human","key":"p2","text":"- [ ] p2","prio":1,"cleanup":0}
{"project":"p","stage":"prod","lane":"human","key":"p3","text":"- [ ] p3","prio":1,"cleanup":0}
{"project":"a","stage":"alpha","lane":"human","key":"a1","text":"- [ ] a1","prio":0}'
  assert_success
  # Cleanup ahead of the rounds sent p1, p2, p3 and never a1.
  assert_equal "$(grep -o '"key":"[a-z0-9]*"' "$NOTES_FIXTURE/prompt" | cut -d'"' -f4 | paste -sd, -)" 'p1,a1,p2'
}

@test "gate names every closed gate, room's own reason included; a dispatch hold is the only answer when it holds" {
  acct
  echo '99.00 99.00 99.00 1/1 1' > "$DISPATCH_LOADAVG"
  run gate
  assert_output --regexp '^no account has room under its weekly pace and after its live sessions, and no other source has room; load 99.00 on [0-9]+ cores is over the [0-9.]+ pace$'
  stub claude-acct 'exit 2'
  run gate
  assert_output --partial 'account usage unreadable (claude-acct room --json gave no answer); load 99.00'
  # A check that prints no hold line (the real one always prints it on exit 1) is a switch nobody can read.
  stub agent-hold 'exit 1'
  run gate
  assert_output 'held (agent-hold dispatch) by agent-hold: agent-hold check dispatch failed, so the switch cannot be read'
  stub agent-hold 'echo "held: dispatch since 2026-11-12T09:04:57-0800 by binks: load 72.9; no new sessions"; exit 1'
  run gate
  assert_output 'held (agent-hold dispatch) by binks: load 72.9; no new sessions'
}

# session-snapshot up releases its dispatch hold once it hands the reopens to the walk (ar-3601): the
# walk itself keeps a pass from starting new work while it runs, and a walk that ended holds nothing.
@test "gate reads closed while a restore walk runs, and open once it ends" {
  acct
  echo "activating" > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run gate
  assert_output --partial 'a restore walk is reopening sessions (fleet-restore.service;'
  echo "inactive" > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run gate
  refute_output --partial 'restore walk'
}

@test "red: a red item merges its own PR: no --pr-only, and its brief names fix-red" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r"
  cmd_start --item r >/dev/null || fail "start r"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial '/one-shot fix r'
  refute_output --partial '--pr-only'
  assert_output --partial 'read ~/.claude/skills/fix-red/SKILL.md first'
  assert_output --partial 'Merge with agent-land <N>'
  refute_output --partial 'this is its escalation'
  # reflective-penguin P2: triage's escalation of a red whose fixes did not hold is the root-cause pass
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug r2 --tags 'red cause:cd34 escalate retry:r' "fix r again" >/dev/null
  cmd_start --item r2 >/dev/null || fail "start r2"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'this is its escalation: before any fix, do the root-cause pass of fix-red section 3'
  refute_output --partial 'this is its cause item'
  # ar-6018: a cause item's brief lists each earlier fix's PR, read from the queue by fleet-triage triage --backs
  : > "$NOTES_FIXTURE/cmds.log"
  stub fleet-triage "echo \"\$*\" >> '$NOTES_FIXTURE/fb.log'; printf 'ar-1\to/r#5\t2026-11-20T00:00:00Z\nar-3\to/r#6\t2026-11-21T00:00:00Z\nprobe\t/st/links.out\n'"
  agent-queue add --project game --slug r3 --tags 'red watch cause:ef56 cause retry:ar-1,ar-3' "check(watch): links tripped since x" >/dev/null
  cmd_start --item r3 >/dev/null || fail "start r3"
  run cat "$NOTES_FIXTURE/fb.log"
  assert_output --regexp '^triage --backs ef56 [0-9]+ links$'
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'came back after each earlier close: o/r#5 (item ar-1, finished 2026-11-20T00:00:00Z), o/r#6 (item ar-3, finished 2026-11-21T00:00:00Z). So this is its cause item, the one owner of the loop'
  assert_output --partial 'before and after (fix-red step 5); the probe output now is in /st/links.out. Before any fix'
  refute_output --partial 'for an alert'
  # an alert's cause item names its rule's for: and threshold as the check that may be wrong
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug r4 --tags 'red alert cause:ab9f cause retry:ar-1,ar-3' "check(alert): Drift on h1" >/dev/null
  cmd_start --item r4 >/dev/null || fail "start r4"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'what it counts; for an alert, its rule'
  assert_output --partial 'for: duration or threshold), not the system'
  # ar-6929: a final item's brief carries what each earlier try recorded, and how to name a human-only step
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug f1 --tags 'red cause:gh78' "fix f" >/dev/null
  agent-queue move f1 done --status cancelled --why 'the cron never ran' >/dev/null
  agent-queue add --project game --slug f2 --tags 'red cause:gh78 final retry:f1' "fix f last" >/dev/null
  cmd_start --item f2 >/dev/null || fail "start f2"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial 'so this is its final item: triage queues none after it. What each earlier item found: f1: the cron never ran.'
  assert_output --partial 'close this item with agent-queue move f2 done --status cancelled --why'
  refute_output --partial 'this is its escalation'
}

@test "promote: --model pins the item's model, as triage's escalation does; without it the item names none" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'deep one' '- [ ] deep one <!-- id:gm-8 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --model opus --raw '- [ ] deep one <!-- id:gm-8 -->'
  assert_success
  run agent-queue show gm-8
  assert_line 'model: opus'
  # NEGATIVE CONTROL: a plain promote leaves the model to the lane
  row game agent 'plain one' '- [ ] plain one <!-- id:gm-9 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] plain one <!-- id:gm-9 -->'
  assert_success
  run agent-queue show gm-9
  refute_line --partial 'model:'
}

# ar-7194: a privacy or terms draft the judge dispatched under legal-pr stops at its PR, parked for the human
@test "legal-pr: promote tags a row the judge dispatched under legal-pr, and only that rule" {
  echo '- (legal-pr) a privacy draft' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  row game agent 'privacy draft' '- [ ] docs(docs): privacy and terms pages <!-- id:gm-20 -->'
  verdict game agent gm-20 dispatch
  jq -c 'if .key == "gm-20" then .rule = "legal-pr" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] docs(docs): privacy and terms pages <!-- id:gm-20 -->'
  assert_success
  run agent-queue show gm-20
  assert_line --regexp '^tags: .*legal-pr'
  # NEGATIVE CONTROL: the same row under `fits` is an ordinary item
  row game agent 'plain docs' '- [ ] docs(docs): plain <!-- id:gm-21 -->'
  verdict game agent gm-21 dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --agent --project game --profile bnb --raw '- [ ] docs(docs): plain <!-- id:gm-21 -->'
  assert_success
  run agent-queue show gm-21
  refute_line --partial 'legal-pr'
}

@test "legal-pr: a restart with no verdict in force still reads the row's earlier item's tag" {
  project game beta "$SANDBOX/repos/game"
  run legal_pr_verdict game agent gm-22
  assert_failure
  agent-queue add --project game --slug gm-22 --tags 'legal-pr' "docs(docs): privacy pages" >/dev/null
  run legal_pr_verdict game agent gm-22
  assert_success
}

@test "legal-pr: the brief runs --pr-only with compliance-counsel and parks the PR with pr_owner human" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug lp --tags 'legal-pr tier2' "docs(docs): privacy and terms pages" >/dev/null
  cmd_start --item lp >/dev/null || fail "start lp"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --partial '/one-shot --pr-only docs(docs): privacy and terms pages'
  assert_output --partial 'compliance-counsel'
  assert_output --partial 'pr=<owner>/<repo>#<N> pr_owner=human; agent-queue move lp review'
  refute_output --partial 'Merge with agent-land'
  # NEGATIVE CONTROL: without the tag the same text merges its own PR and sets no owner
  : > "$NOTES_FIXTURE/cmds.log"
  agent-queue add --project game --slug lq --tags 'tier2' "docs(docs): privacy and terms pages" >/dev/null
  cmd_start --item lq >/dev/null || fail "start lq"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial '--pr-only'
  refute_output --partial 'pr_owner=human'
  assert_output --partial 'Merge with agent-land <N>'
}

@test "canary: a canary item starts on its task as written: no /one-shot and no PR or landing lines" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  cmd_start --item c >/dev/null || fail "start c"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_output --regexp 'bypassPermissions Canary\\ eval\\ c:\\ run\\ fleet-bench\\ canary\\ start\\ c$'
  refute_output --partial '/one-shot'
  refute_output --partial 'Run agent-land in the foreground'
  refute_output --partial 'PR body'
}

@test "red: a plain item's brief does not name fix-red" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug p --tags 'ui' "fix p"
  cmd_start --item p >/dev/null || fail "start p"
  run cat "$NOTES_FIXTURE/cmds.log"
  refute_output --partial 'fix-red'
}

@test "next_items keeps the queue's order (agent-queue owns it) and keeps a gateway one" {
  runnable() {
    printf '%s\n' '{"slug":"r1","tags":"red"}' '{"slug":"c","tags":"cleanup"}' '{"slug":"g","agent":"lazer"}' '{"slug":"a"}'
  }
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'r1 c g a '
}

@test "next_items from the real queue: a low red, then the high items by queued time; a cleanup tag does not reorder" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug plain "plain"
  agent-queue add --project game --slug tidy --tags cleanup "tidy"
  agent-queue add --project game --slug broke --priority low --tags 'red cause:ab12' "broke"
  stub fleet-presence 'echo away 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'broke plain tidy '
}

@test "next_items from the real queue: a sprint item goes after red and urgent, before the project rank and a plain high item" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug plain "plain"
  agent-queue add --project game --slug sp --tags sprint "sprint row"
  agent-queue add --project game --slug urg --priority urgent "urgent"
  agent-queue add --project game --slug broke --priority low --tags 'red cause:ab12' "broke"
  stub fleet-presence 'echo away 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | tr '\n' ' ')" 'broke urg sp plain '
}
