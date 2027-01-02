#!/usr/bin/env bats
# fleet-dispatch, how picks rank, size, and the briefs an item starts with.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'

@test "the shipped registry: every project's board, both lanes, never tier 3" {
  export DISPATCH_WORKERS="$REPO_ROOT/.config/fleet-dispatch/workers.json"
  project unity-core-playground beta "$SANDBOX/repos/game"
  project platform prod "$SANDBOX/repos/app"
  row unity-core-playground agent 'an ask' '- [ ] an ask #requested #tier/2'
  row unity-core-playground agent 'plain' '- [ ] plain'
  row unity-core-playground agent 'tier three' '- [ ] tier three #tier/3'
  row unity-core-playground human 'human plain' '- [ ] human plain'
  row platform agent 'platform plain' '- [ ] platform plain'
  run cmd_candidates
  assert_equal "$(jq -sr 'sort_by(.wrank) | map("\(.key)=\(.worker)") | join(",")' <<<"$output")" 'human plain=board,an ask=board,plain=board,platform plain=board'
}

@test "the shipped registry: the AI systems and the home cluster have a day worker, under the same tier ceiling; an off project (finance, in the conf) has none" {
  export DISPATCH_WORKERS="$REPO_ROOT/.config/fleet-dispatch/workers.json" DISPATCH_OFF_PROJECTS=finance
  mkdir -p "$SANDBOX/repos/ar" "$SANDBOX/repos/hc" "$SANDBOX/repos/fin"
  project agent-runtime alpha "$SANDBOX/repos/ar"
  project home-config alpha "$SANDBOX/repos/hc"
  project finance alpha "$SANDBOX/repos/fin"
  row agent-runtime agent 'ar fix' '- [ ] fix(intake): retry a failed sweep'
  row agent-runtime agent 'ar ci' '- [ ] ci(runners): the pool'
  row home-config agent 'hc row' '- [ ] chore(dns): tidy a record'
  row finance agent 'fin row' '- [ ] chore(budget): a sheet'
  OFF_SAY=1 run --separate-stderr cmd_candidates
  assert_equal "$(jq -sr 'sort_by(.key) | map("\(.key)=\(.worker)") | join(",")' <<<"$output")" 'ar fix=board,hc row=board'
  assert_equal "$stderr" 'fleet-dispatch: no worker covers finance: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
}

@test "runnable: an item waits while another holds a file its task names; one that names no path, a red, and one on another file or project start (ar-10415)" {
  worktree_changing live-wt lib/a.sh docs/b.md
  task_item live lab:live-wt running agent-runtime 'fix lib/a.sh'
  task_item hit '' queued agent-runtime 'edit lib/a.sh to drop x'
  task_item other '' queued agent-runtime 'edit lib/other.sh'
  task_item nopath '' queued agent-runtime 'tidy the docs'
  task_item red '' queued agent-runtime 'fix lib/a.sh'
  sed -i '/^---$/i tags: red' "$AGENT_QUEUE_DIR"/queued/*-red.md
  task_item sibling '' queued game 'edit lib/a.sh'
  task_item case '' queued agent-runtime 'edit Docs/B.md'
  run lock_holders
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd' ')" "$(printf 'live\tagent-runtime:docs/b.md live\tagent-runtime:lib/a.sh')"
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'nopath,other,red,sibling'
  run runnable_held
  assert_equal "$(jq -r '"\(.slug) \(.held.gate) \(.held.by) \(.held.lock)"' <<<"$output" | sort)" "$(printf 'case files live agent-runtime:docs/b.md\nhit files live agent-runtime:lib/a.sh')"
  # The live one done, the file is free.
  agent-queue move live done --status ok >/dev/null
  run runnable
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'case,hit,nopath,other,red,sibling'
}

# 2026-12-21 (ar-11166): forge-pr files asked GitHub for every PR, a 404 for home-config's, so its items locked by task text.
@test "lock_holders: a Forgejo PR's files are read from its own forge, a GitHub PR's from gh, for one checkout with both remotes (ar-11166)" {
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin https://github.com/O/game.git
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example.test/o/game.git
  project game beta "$SANDBOX/repos/game"
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'cat >/dev/null
case "${*: -1}" in */api/v1/repos/o/game/pulls/12/files\?*) echo "[{\"filename\":\"roles/new.yml\",\"previous_filename\":\"roles/old.yml\"}]" ;; *) exit 22 ;; esac'
  gh_script 'case "$*" in "api repos/O/game/pulls/13/files "*) echo src/gh.rs ;; *) echo "{\"message\":\"Not Found\"}"; exit 1 ;; esac'
  started_item fj '' '' '' '' review
  sed -i '/^---$/i pr: o/game#12' "$AGENT_QUEUE_DIR"/review/*-fj.md
  started_item gh ''
  sed -i '/^---$/i pr: O/game#13' "$AGENT_QUEUE_DIR"/running/*-gh.md
  run lock_holders
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd' ')" "$(printf 'fj\tgame:roles/new.yml fj\tgame:roles/old.yml gh\tgame:src/gh.rs')"
}

@test "runnable: a PR whose file list is past the 128 KB argv cap still lists the queue, and a failed read fails next_items (2026-12-18)" {
  # shellcheck disable=SC2016 # the stub's own $i
  stub_pr_files 'for i in $(seq 1 2000); do printf "Assets/Game/Some/Deep/Unity/Folder/Path/file_%05d_long_enough_name_to_pass_the_cap.cs\n" "$i"; done'
  started_item big '' '' '' '' running agent-runtime
  sed -i '/^---$/i open_pr: o/x#4' "$AGENT_QUEUE_DIR"/running/*-big.md
  task_item free '' queued agent-runtime 'edit lib/free.sh'
  task_item clash '' queued agent-runtime 'edit Assets/Game/Some/Deep/Unity/Folder/Path/file_00007_long_enough_name_to_pass_the_cap.cs'
  run lock_holders
  assert [ "${#output}" -gt 131072 ]
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output")" 'free'
  run runnable_held
  assert_equal "$(jq -r '"\(.slug) \(.held.by)"' <<<"$output")" 'clash big'
  # the active read fails as a locked queue does: no runnable item is named from an empty one
  local real="$SANDBOX/bin/agent-queue.real"
  cp -P "$SANDBOX/bin/agent-queue" "$real"
  stub agent-queue "if [ \"\$1\" = list ] && [[ \" \$* \" == *' active '* ]]; then exit 1; fi; exec '$real' \"\$@\""
  unset SCRATCH ACTIVE_SNAP
  run next_items
  assert_failure
  assert_output --partial 'lock_holders could not read'
}

# pr_files_stub -- every PR lists one file of its own, src/<repo>_<N>.c, so the item holding it is the one a test names.
# shellcheck disable=SC2016 # the stub's own arguments
pr_files_stub() { stub_pr_files 'printf "src/%s_%s.c\n" "${1#*/}" "$2"'; }
holders() { lock_holders | cut -f1 | sort -u | paste -sd' '; }

@test "lock_holders: a parked partial whose rest the PR store reads closed unmerged holds nothing; a rest still open, or a store that cannot be read, holds (ar-9835)" {
  pr_files_stub
  # parked <slug> <pr> <open_pr> <landed_by> [state] -- review ones carry reap's land marker, as in the ar-9022 case
  parked() {
    started_item "$1" "lab:game-$1" run '' '' "${5:-review}"
    sed -i -e "/^---\$/i pr: $2" -e "/^---\$/i open_pr: $3" -e "/^---\$/i landed_by: $4" -e "/^---\$/i partial: yes" \
      "$AGENT_QUEUE_DIR/${5:-review}"/*-"$1".md
    [ "${5:-review}" != queued ] || sed -i '/^---$/i tags: ask:a1' "$AGENT_QUEUE_DIR/queued"/*-"$1".md
    [ "${5:-review}" != review ] || { mkdir -p "$FLEET_DISPATCH_DIR/stuck"
      printf '1 0\n%s\n' 'chore(land): o/core#3 merged as a partial and two runs ended without the final landing; land the rest or close it' \
        > "$FLEET_DISPATCH_DIR/stuck/$1"; }
  }
  # ar-9068's shape: the private half landed, the public half (open_pr:) closed unmerged; refs in another case.
  parked closed-rest 'o/core#3' 'O/Game#12' 's1=o/core#3'
  parked half-closed 'o/core#4 o/game#13 o/game#14' '' 's1=o/core#4'
  parked asked-closed 'o/core#5 o/game#15' '' 's1=o/core#5' queued
  ss_answer prs.all.out '[{"repo": "o/game", "number": 12, "state": "CLOSED"}, {"repo": "o/game", "number": 13, "state": "CLOSED"},
    {"repo": "o/game", "number": 15, "state": "CLOSED"}]'
  run holders
  assert_success
  assert_equal "$output" 'half-closed'
  assert_called 'schedules-sync prs all --state closed'
  # The store cannot say: every one in review holds, as before; the one queued on its ask holds none either way (ar-10408).
  ss_answer prs.all.rc 3
  run holders
  assert_success
  assert_equal "$output" 'closed-rest half-closed'
}

@test "lock_holders: with no parked partial waiting on a PR the PR store is not read (ar-9835)" {
  pr_files_stub
  started_item busy-one lab:game-1 run
  sed -i '/^---$/i open_pr: o/game#9' "$AGENT_QUEUE_DIR"/running/*-busy-one.md
  ss_answer prs.all.out '[]'
  run lock_holders
  assert_success
  assert_equal "$output" "$(printf 'busy-one\tgame:src/game_9.c')"
  assert_not_called 'schedules-sync prs'
}

@test "suggest: every open agent row and each human row a worker takes, auto or not, with its verdict; it never judges" {
  echo '{"board": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  export DISPATCH_OFF_PROJECTS=app
  project game beta "$SANDBOX/repos/game"
  project app alpha "$SANDBOX/repos/app"
  mkdir -p "$SANDBOX/repos/sketch"
  project sketch draft "$SANDBOX/repos/sketch"
  row game agent 'game judged' "- [ ] game judged #high $T"
  row game agent 'game busy' "- [ ] game busy $T"
  row game agent 'game new' "- [ ] game new $T"
  row app agent 'app row' "- [ ] app row #high $T"
  row game human 'game human' "- [ ] game human $T"
  row app human 'app human' "- [ ] app human $T"
  row sketch agent 'sketch row' "- [ ] sketch row $T"
  verdict game agent 'game judged' dispatch
  verdict game agent 'game busy' dispatch S 1 combat
  run cmd_suggest
  assert_success
  assert_output "auto  unjudged  game game human  [board, #normal, beta]
auto  dispatch  game game judged  [board, #high, beta]
auto  dispatch  game game busy  [board, #normal, beta]
auto  unjudged  game game new  [board, #normal, beta]
man   unjudged  app app row  [#high, alpha]  blocked: no worker covers app: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human"
  refute_output --partial 'app human'
  refute_output --partial 'sketch'
  run grep -c 'judge called' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A policy that drops the rule the verdicts name leaves them unusable, so the list says unjudged, not dispatch.
  echo 'policy v2' > "$DISPATCH_POLICY"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.verdict)/\(.auto)"' <<<"$output" | paste -sd' ')" \
    'game human=unjudged/true game judged=unjudged/true game busy=unjudged/true game new=unjudged/true app row=unjudged/false'
}

@test "suggest: reads the profiles run reads (DISPATCH_PROFILES), never a list derived from notes projects --stats" {
  export DISPATCH_PROFILES="bnb personal"
  project game beta "$SANDBOX/repos/game"
  row game agent 'game row' "- [ ] game row $T"
  run cmd_suggest --json
  assert_success
  assert_equal "$(grep -c '^notes --profile bnb projects' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c '^notes --profile personal projects' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c '^notes --profile [a-z]* projects' "$NOTES_FIXTURE/calls.log")" 2
  run grep -c -- '--stats' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "suggest: says so when no project has an open agent row" {
  project game beta "$SANDBOX/repos/game"
  run cmd_suggest
  assert_success
  assert_output 'suggest: no open agent row'
  run cmd_suggest --json
  assert_success
  assert_output ''
}

@test "rank-fields --missing 1 ranks a row with no why and leaves one that has a why; a line that is no JSON fails the op" {
  run dispatch_store rank-fields --today 2026-11-05 --missing 1 <<<'{"text":"- [ ] a #due1105","stage":"beta","prio":1}
{"text":"x","why":"kept","stage":"beta"}'
  assert_success
  assert_equal "$(jq -r .why <<<"$output" | paste -sd'|')" 'due today, #high, beta|kept'
  run dispatch_store rank-fields --today 2026-11-05 <<<'{"text":"a"}
not json'
  assert_failure
}

@test "kinds: kinds.json names every notes-cli row type and no other, each with rank, entry, rung, exit and enabled, and none with stages or off" {
  run kinds_match "$DISPATCH_KINDS"
  assert_success
  # negative controls: a key ROW_TYPES lacks, a type missing, and an entry with no rung each fail
  jq '. + {bug: .fix}' "$DISPATCH_KINDS" > "$SANDBOX/extra.json"
  run kinds_match "$SANDBOX/extra.json"
  assert_failure
  jq 'del(.perf)' "$DISPATCH_KINDS" > "$SANDBOX/fewer.json"
  run kinds_match "$SANDBOX/fewer.json"
  assert_failure
  jq 'del(.fix.rung)' "$DISPATCH_KINDS" > "$SANDBOX/norung.json"
  run kinds_match "$SANDBOX/norung.json"
  assert_failure
  jq '.fix.stages = ["dev"]' "$DISPATCH_KINDS" > "$SANDBOX/stages.json"
  run kinds_match "$SANDBOX/stages.json"
  assert_failure
  # a release row dispatches by default (ar-7792); a trainee never takes one, whose sandbox cannot reach its live proof
  assert_equal "$(jq -c '.release | [.enabled, .trainee]' "$DISPATCH_KINDS")" '[true,false]'
}

@test "candidates: a kind that is off and a parent row never reach the judge; suggest says why" {
  jq -n '{fix: {rank: 0, entry: "/one-shot", rung: "build", exit: "pr", enabled: true},
          feat: {rank: 1, entry: "/one-shot", rung: "build", exit: "pr", enabled: true},
          chore: {rank: 1, entry: "/one-shot", rung: "build", exit: "pr", enabled: false},
          decide: {rank: 1, entry: "", rung: "human", exit: "ask", enabled: false},
          epic: {rank: 1, entry: "", rung: "human", exit: "none", enabled: false}}' > "$SANDBOX/kinds.json"
  export DISPATCH_KINDS="$SANDBOX/kinds.json"
  project game beta "$SANDBOX/repos/game"
  project app alpha "$SANDBOX/repos/app"
  row game agent gm-1 "- [ ] fix(game): the score is wrong $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] decide(game): which mode first $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] chore(game): tidy the docs $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] epic(game): the new mode $T <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): the mode's parent story $T <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): one leaf of it #of/gm-5 $T <!-- id:gm-6 -->"
  row app agent ap-1 "- [ ] feat(app): a new page $T <!-- id:ap-1 -->"
  row app agent ap-2 "- [ ] plain app row $T <!-- id:ap-2 -->"
  board_row game agent gm-6 '["of/gm-5"]' '[]'
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gm-1,gm-6,ap-1,ap-2'
  run cmd_suggest --json
  assert_success
  b() { jq -r --arg k "$1" 'select(.key == $k) | .blocked | join("; ")' <<<"$output"; }
  assert_equal "$(b gm-2)" 'kind decide is off'
  assert_equal "$(b gm-3)" 'kind chore is off'
  assert_equal "$(b gm-4)" 'kind epic is off'
  assert_equal "$(b gm-5)" 'a parent: open rows name it in #of/'
  # negative control: an enabled kind at an alpha project is the stage's to judge, not the registry's
  assert_equal "$(b ap-1)" ''
  assert_equal "$(b gm-1)" ''
  # A closed child holds nothing: with no open row naming it, the parent is a row like any other.
  : > "$NOTES_FIXTURE/board.rows"
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gm-1,gm-5,gm-6,ap-1,ap-2'
  # A child aimed at a later release is out of the feed's rows and still holds its parent: the
  # feed's open_of reads every release (ar-1836 ran empty twice under ar-5600, tagged #v0.3.1).
  # The child is no candidate either: the open-release list leaves it out, as notes does.
  rm "$NOTES_FIXTURE/board.rows"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  sed -i '/^gm-6\t/s/#of\/gm-5/#of\/gm-5 #v2.0.0/' "$NOTES_FIXTURE/rows.game.agent"
  run bash -c 'notes board --json | jq -r "[.rows[].id] | index(\"gm-6\")"'
  assert_output null
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gm-1,ap-1,ap-2'
  # A feed with no open_of (a notes built before it) knows no parent: no row starts, and it says so.
  touch "$NOTES_FIXTURE/board.no_open_of"
  run cmd_candidates
  assert_success
  assert_output --partial 'has no open_of'
  refute_output --partial '"key":'
  # The judge's policy names every kind the shipped registry turns off, and no kind it leaves on.
  local kinds="$REPO_ROOT/.config/fleet-dispatch/kinds.json" line off
  line=$(grep -F 'never reach you: today that is' "$REPO_ROOT/.config/fleet-dispatch/policy.md")
  off=${line#*never reach you: today that is }; off=${off%%, which*}
  assert_equal "$(grep -o '`[a-z]*`' <<<"$off" | tr -d '`' | sort | paste -sd,)" \
    "$(jq -r 'to_entries[] | select(.value.enabled | not) | .key' "$kinds" | sort | paste -sd,)"
  jq -e '.research.enabled' "$kinds" >/dev/null || fail 'research is off in kinds.json'
  [[ "$line" == *'`research` is enabled on that rung, so its rows do reach you.'* ]] || fail "$line"
}

@test "size_back: the judge's size goes onto an unsized row, and the verdict holds for the tagged text" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] unsized $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] sized #size/m $T <!-- id:gm-2 -->"
  row game agent 'no id' "- [ ] no id yet $T"
  echo '{"verdicts":[{"project":"game","owner":"agent","key":"gm-1","tier":1,"size":"S","clear":true,"agent_only":true,"area":"a","verdict":"dispatch","rule":"fits","reason":"r"},{"project":"game","owner":"agent","key":"gm-2","tier":1,"size":"S","clear":true,"agent_only":true,"area":"b","verdict":"dispatch","rule":"fits","reason":"r"},{"project":"game","owner":"agent","key":"no id","tier":1,"size":"M","clear":true,"agent_only":true,"area":"c","verdict":"dispatch","rule":"fits","reason":"r"}]}' > "$NOTES_FIXTURE/judge.out"
  judge "$(cmd_candidates)"
  run grep -F ' tag --add ' "$NOTES_FIXTURE/calls.log"
  assert_output --partial 'ptask game --owner agent tag --add size/s gm-1'
  refute_output --partial 'gm-2'
  refute_output --partial 'no id'
  run awk -F'\t' '$1 == "gm-1" { print $2 }' "$NOTES_FIXTURE/rows.game.agent"
  assert_output "- [ ] unsized $T #size/s <!-- id:gm-1 -->"
  # Not judged twice: the verdict holds for the row's new text.
  run cmd_candidates
  assert_output ''
}

# resumable: codex resumes, and thread th-1 has its rollout here, so a codex item naming it gets the resume brief.
resumable() {
  echo '{"harnesses": {"codex": {"headless": true, "resume": true}}}' > "$SANDBOX/resume.json"; HARNESSES=$SANDBOX/resume.json
  CODEX_SESSIONS=$SANDBOX/threads; mkdir -p "$CODEX_SESSIONS"; : > "$CODEX_SESSIONS/rollout-1-th-1.jsonl"
}

@test "item_brief: an item the judge's answer released is told that answer as the judge's, or the human's override (ar-10766)" {
  resumable
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  local f="$AGENT_ASK_ROOT/game/j1.md"
  printf 'id: j1\nquestion: which room?\nstatus: answered\nanswer: a\nanswered_by: judge\noptions: a|b|c\noption_notes: two hosts|one host|none\n' > "$f"
  it() { jq -cn --arg x "$1" '{slug: "s", mode: "oneshot", title: "plain task", task: "plain task", tags: "ask:j1=a+b+c"} + ($x | fromjson)'; }
  local line='The judge, not the human, answered this in ask j1, so follow it: which room? Answer: a (two hosts)'
  # The gate: held while the ask is pending, clear on the judge's answer, so the item starts and its brief must name it.
  held() { agent-queue list --json --state queued,held | jq -r 'select(.slug == "held") | .hold // ""'; }
  agent-queue add --project game --slug held --tags 'ask:j1=a+b+c' "plain task" >/dev/null
  assert_equal "$(held)" ''
  sed -i 's/^status: answered/status: pending/' "$f"
  [ -n "$(held)" ] || fail "a pending ask did not hold the item"
  sed -i 's/^status: pending/status: answered/' "$f"
  run item_brief "$(it '{}')"
  assert_line "$line"
  run item_brief "$(it '{}')" claude-cloud
  assert_line "$line"
  run item_brief "$(it '{"started":"2026-12-10T02:00:00Z","agent":"codex","sessions":"th-1"}')" codex
  assert_line --index 0 --partial 'Your last run on it'
  assert_line "$line"
  # A judge's answer approves no plan: a headless plan item still plans first.
  run item_brief "$(it '{"mode":"plan"}')" codex
  assert_output --partial 'plan first'
  refute_output --partial 'the human has decided on below'
  # The human overrode the judge: the brief says theirs, never the answer they replaced.
  echo 'judge_override: b' >> "$f"
  run item_brief "$(it '{}')"
  assert_line 'The human already decided this in ask j1, so follow it: which room? Answer: b (one host)'
  refute_output --partial 'The judge'
}

@test "every brief that starts or resumes a Claude session has a line agent-panel reads as not the human" {
  # agent-panel's human_at skips a prompt typed-prefixes.conf calls fleet-typed; a brief without
  # one reads as the human typing and holds the session open for the human keep.
  local b
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  project game beta "$SANDBOX/repos/game"
  marked() { agent-ask typed --fleet "$1" || { echo "no line of typed-prefixes.conf starts: $1"; return 1; }; }
  for b in \
    '{"slug": "s", "mode": "oneshot", "project": "game", "title": "plain task", "task": "plain task"}' \
    '{"slug": "s", "mode": "oneshot", "project": "game", "title": "plain task", "task": "plain task", "tags": "ui"}' \
    '{"slug": "s", "mode": "oneshot", "project": "game", "title": "x", "task": "x", "pr": "o/r#1", "fix_tries": "1 abc"}' \
    '{"slug": "s", "mode": "oneshot", "project": "game", "title": "x", "task": "x", "pr": "o/r#1", "pr_owner": "land", "land_tries": "1 abc"}' \
    '{"slug": "r", "mode": "oneshot", "project": "game", "title": "research(game): which", "task": "research(game): which", "type": "research", "row": "game:ar-9", "owner": "agent"}' \
    '{"slug": "rel", "mode": "oneshot", "project": "game", "title": "ship the games", "task": "ship the games", "type": "release"}'; do
    marked "$(item_brief "$b")"
  done
  resumable
  b=$(item_brief '{"slug": "s", "agent": "codex", "sessions": "th-1", "end_reason": "limit"}' codex)
  [[ "$b" == *'Your last run on it'* ]] || fail "not the resume brief: $b"
  marked "$b"
  marked "$(item_brief '{"slug": "s", "agent": "codex", "sessions": "th-1"}' codex)"
  # Negative control: the raw task alone is the human's words, unmarked.
  run marked "plain task"
  assert_failure
}
