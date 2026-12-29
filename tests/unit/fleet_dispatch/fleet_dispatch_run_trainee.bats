#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of six files (fleet_dispatch_run_trainee.bats, _part2 to _part6), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all five use are in fleet_dispatch_run_trainee.bash beside them.

load 'fleet_dispatch_run_trainee'

@test "trainee floor: a trainee harness that does not spend the gateway starts on a red cluster (ar-4889)" {
  trainee_ready
  srcs go:ok:0.1 codex:reserve:5
  export ACCT_FLEET_CAP=6
  fleet_state 8
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  gateway_up
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  harness_set '.harnesses.gotrain.launcher = "codex"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  # The floor and route let t-one through to the start; what refuses it there is the launcher's own allowlist guard.
  refute_output --partial 'the cluster is red'
  refute_output --partial 'trainee floor: shut'
  assert_output --partial 'start: gotrain has a projects allowlist'
}

@test "trainee floor: with no queued row it takes, it promotes and starts the top board row naming only tracked shell, bats or docs files; a cargo-tree, untracked or sensitive row stays" {
  trainee_ready
  export ACCT_FLEET_CAP=6
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts" "$r/crate/src"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  printf '[package]\n' > "$r/crate/Cargo.toml"; printf 'fn main() {}\n' > "$r/crate/src/main.rs"; printf '#!/bin/sh\n' > "$r/crate/build.sh"; printf "# crate\n" > "$r/crate/README.md"
  mkdir -p "$r/web"; printf "{}\n" > "$r/web/package.json"; printf "# web\n" > "$r/web/README.md"; printf "x\n" > "$r/web/index.js"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  local k
  for k in rs:crate/src/main.rs crate:crate/build.sh gone:scripts/gone.sh word:'scripts/setup secretword'; do
    row game agent "tr-${k%%:*}" "- [ ] fix(menu): fix ${k#*:} #pts/1 #high $T <!-- id:tr-${k%%:*} -->"
    verdict game agent "tr-${k%%:*}" dispatch
  done
  row game agent tr-ok "- [ ] fix(menu): fix scripts/setup #pts/1 #low $T <!-- id:tr-ok -->"
  verdict game agent tr-ok dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item tr-ok on gotrain'
  assert_output --regexp 'started queue item tr-ok on gotrain \((glm|kimi)\), a trainee run .*, on the trainee floor'
  assert_equal "$(qfield "$(qitem running tr-ok)" from)" 'board:game:tr-ok'
  # The pass's own fill may queue the refused rows for a Claude session; the trainee floor takes none.
  for k in rs crate gone word; do
    refute_output --partial "started queue item tr-$k on gotrain"
  done
  # Each refusal here is the public check's: the item passes every row test before it.
  pub() { run trainee_why "{\"project\":\"game\",\"tags\":\"tier1\",\"points\":1,\"title\":\"fix $1\",\"task\":\"fix $1\"}"; }
  pub crate/src/main.rs; assert_failure; assert_output 'it names crate/src/main.rs, which is no markdown file, nor a shell or bats file outside a cargo or npm tree'
  pub crate/build.sh; assert_failure; assert_output 'it names crate/build.sh, which is no markdown file, nor a shell or bats file outside a cargo or npm tree'
  # Editing markdown needs no cargo or npm, so a crate's or a package's README passes, and naming it
  # beside the tree's code still refuses the row for the code.
  pub crate/README.md; assert_success
  pub web/README.md; assert_success
  pub 'crate/README.md and crate/src/main.rs'; assert_failure
  assert_output 'it names crate/src/main.rs, which is no markdown file, nor a shell or bats file outside a cargo or npm tree'
  pub 'web/README.md and web/index.js'; assert_failure
  assert_output 'it names web/index.js, which is no markdown file, nor a shell or bats file outside a cargo or npm tree'
  pub scripts/gone.sh; assert_failure; assert_output "it names scripts/gone.sh, which $r does not track"
  pub 'scripts/setup secretword'; assert_failure; assert_output "its words match $r/.githooks/sensitive-tokens.txt"
  # In a repo with a cargo or npm tree, a row that names no file is refused: its fix mostly sat in that tree, a .yml or
  # another repo, and 9 of 13 such runs ended blocked (ar-11912). With no such tree it still passes (ar-4739, trainee-pool below).
  pub 'the menu'; assert_failure; assert_output "it names no file the sandbox can build, and $r holds a cargo or npm tree"
  pub scripts/setup; assert_success
  # A bare word the repo does not track (a jq field, a runtime file) and a template path are no file
  # the row names, so they do not refuse it (ar-71, ar-77 on 2026-11-18).
  pub 'scripts/setup when .fact in state.json differs'; assert_success
  pub 'scripts/setup and its unit@<name>.service.d/x.conf'; assert_success
  # A trainee's brief names the files the diff review takes, with the repo's cargo and npm trees, and the way out
  # when the task needs another (ar-5117).
  HARNESSES=$DISPATCH_HARNESSES run item_brief '{"project":"game","task":"fix scripts/setup"}' gotrain
  assert_success
  assert_line --index 0 'fix scripts/setup'
  assert_output --partial 'in no directory holding a Cargo.toml or package.json (crate, web), and leave no scratch file'
  assert_output --partial 'If the task needs another file, change nothing and write blocked in .no-diff.'
  # The end-of-run contract: edits or a .no-diff, a final message counts for nothing, and a command is run in the foreground (ar-4265).
  assert_output --partial 'Before you stop, the worktree holds one of two things: your edits, or a file named .no-diff whose first line is already-fixed'
  assert_output --partial 'Your final message is thrown away'
  assert_output --partial 'Run each command in the foreground and wait for it'
  pub 'the .fact in state.json'; assert_failure; assert_output "it names no file the sandbox can build, and $r holds a cargo or npm tree"
  # Words with one slash and no dot, or no letter, are no path (ar-5747), and a :line suffix names its file.
  pub 'scripts/setup and/or 0/5 of 11-20/21 per /86400, see /wind-down and ar-60/#3320'; assert_success
  pub 'scripts/setup:12 and scripts/setup:3-9. and scripts/setup:12:5'; assert_success
  # A #tag in brackets or backticks is no path either: ar-6346's brief said "at: gate (#at/2026-11-22/1800 on ...)".
  pub 'scripts/setup once its gate (#at/2026-11-22/1800 on ar-3264) and `#after/ar-1` clear'; assert_success
  # pub writes the text into JSON, so a double quote goes in escaped.
  pub 'scripts/setup after \"#after/ar-1\" and (#at/1)'; assert_success
  pub '\"#after/ar-1\" scripts/gone.sh'; assert_failure; assert_output "it names scripts/gone.sh, which $r does not track"
  pub 'crate/src/main.rs:40:5'; assert_failure
  assert_output 'it names crate/src/main.rs, which is no markdown file, nor a shell or bats file outside a cargo or npm tree'
  pub 'dispatch/log.md'; assert_failure; assert_output "it names dispatch/log.md, which $r does not track"
  pub 'queue/running/x'; assert_failure; assert_output "it names queue/running/x, which $r does not track"
  # A repo not in DISPATCH_TRAINEE_REPOS is refused whatever the row says.
  DISPATCH_TRAINEE_REPOS=/elsewhere pub scripts/setup; assert_failure
  assert_output "its repo $r is not one a trainee may see (DISPATCH_TRAINEE_REPOS)"
}

@test "trainee floor: it reads every area's rows, so a row behind a higher one of its area that it cannot take still starts" {
  trainee_ready
  export ACCT_FLEET_CAP=6
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  # One area (menu): the top row names a file the repo does not track, the one behind it a tracked one.
  row game agent tr-top "- [ ] fix(menu): fix scripts/gone.sh #pts/1 #high $T <!-- id:tr-top -->"
  verdict game agent tr-top dispatch S 1 menu
  row game agent tr-ok "- [ ] fix(menu): fix scripts/setup #pts/1 #low $T <!-- id:tr-ok -->"
  verdict game agent tr-ok dispatch S 1 menu
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item tr-ok on gotrain'
  refute_output --partial 'started queue item tr-top on gotrain'
}

@test "trainee-pool: counts the board rows a trainee takes and each refusal of the rest, by the floor's own checks" {
  trainee_ready
  export ACCT_FLEET_CAP=6
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  local k
  for k in ok1:'fix scripts/setup #pts/1' ok2:'fix scripts/setup again #pts/1' nofile1:'fix the menu #pts/1' nofile2:'fix the save #pts/1' \
    big:'fix scripts/setup #pts/8' nopts:'fix scripts/setup'; do
    row game agent "tp-${k%%:*}" "- [ ] fix(menu): ${k#*:} #low $T <!-- id:tp-${k%%:*} -->"
    verdict game agent "tp-${k%%:*}" dispatch S 1 "area-${k%%:*}"
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  # The fixture board holds one more row of its own, so count by reason, and the rows by their sum.
  # In a repo with no cargo or npm tree, a row that names no file is one a trainee takes (ar-4739, ar-11912).
  assert_equal "$(jq -r '.eligible' <<<"$output")" 4
  assert_equal "$(jq -r '.rows - .eligible - ([.refused[].count] | add)' <<<"$output")" 0
  assert_equal "$(jq -r '[.refused[] | select(.why | test("names no file"))] | length' <<<"$output")" 0
  assert_equal "$(jq -r '.refused[] | select(.why | test("points")) | "\(.count) \(.why)"' <<<"$output")" "1 it is N points, and a trainee takes N at most"
  assert_equal "$(jq -r '.refused[] | select(.why | test("no #pts")) | .why' <<<"$output")" "it carries no #pts/N"
  # The text form leads with the count a pass would draw from.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool
  assert_success
  assert_line --index 0 --partial 'trainee pool: 4 of '
  assert_line --partial 'trainee floor: '
  # Per source (trainee-steady-queue P3): its slots and their basis, busy, and the next board row its harness takes.
  jq -c '.[0] += {max_live: 3, max_live_basis: "40 rpm over 13 a run", live: 1}' "$NOTES_FIXTURE/sources.json" > "$SANDBOX/s.tmp" &&
    mv "$SANDBOX/s.tmp" "$NOTES_FIXTURE/sources.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '.sources[] | [.name, .slots, .basis, .busy, .room, .next[0].harness, .next[0].from]' <<<"$output")" \
    '["go",3,"40 rpm over 13 a run",1,true,"gotrain","board"]'
  [[ "$(jq -r '.sources[0].next[0].id' <<<"$output")" =~ ^tp-(ok|nofile)[12]$ ]] || fail "next row: $output"
  # A queued item it takes comes first, as the floor's own pick does.
  agent-queue add --project game --slug tp-q --priority low --tags tier1 "Fix scripts/setup once more #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool
  assert_success
  assert_line 'source go: 3 slots (40 rpm over 13 a run), 1 busy, open'
  assert_line --regexp '^  gotrain next: queue game tp-q: '
  # With no Claude account to pick, room --json exits 1 with its answer whole: the sources still show their slots.
  echo 1 > "$NOTES_FIXTURE/room.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool
  assert_success
  assert_line 'source go: 3 slots (40 rpm over 13 a run), 1 busy, open'
}

# 2026-11-20 (trainee-steady-queue P1): ocfree and nim each held a running row and a diff waiting in review
# for a batch review queued on claude, so max_open (3, counting review) and Claude's room decided when a slot freed.
@test "trainee floor: a waiting diff holds no live slot, and a harness at max_waiting (2 when unset) takes no more" {
  trainee_ready
  local s
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null
  done
  agent-queue move w-1 review >/dev/null
  # Negative control: w-2 still runs, so it is no waiting diff (its live slot is the source's, claude-acct room --source).
  run ladder_counts gotrain
  assert_output 1
  # w-2's run ends too: two diffs wait, under a max_waiting of 3.
  agent-queue move w-2 review >/dev/null
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":3}' run ladder_open_why gotrain
  assert_success
  run ladder_counts gotrain
  assert_output 2
  # The same open harness with the trainee block off (model-lane prints {}, or no candidates): shut, so a direct run
  # (direct_why asks ladder_open_why), which lands with no review, stops with it.
  TRAINEE_CONF='{"max_waiting":3}' run ladder_open_why gotrain
  assert_failure; assert_output 'lanes.yaml has no trainee: lane (model-lane trainee)'
  TRAINEE_CONF='{}' run ladder_open_why gotrain
  assert_failure; assert_output 'lanes.yaml has no trainee: lane (model-lane trainee)'
  # Two diffs wait: the default max_waiting (2) shuts the harness, and the lane's own number wins.
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}]}' run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain holds 2 waiting diffs, its max_waiting in lanes.yaml'
  TRAINEE_CONF='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":2}' run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain holds 2 waiting diffs, its max_waiting in lanes.yaml'
  # A row on another harness, or one no ladder run took, counts toward neither.
  agent-queue add --project game --slug other-1 --agent gotrain "Fix the load label" >/dev/null
  agent-queue move other-1 running >/dev/null; agent-queue move other-1 review >/dev/null
  run ladder_counts gotrain
  assert_output 2
}

# 2026-12-20: eight trainee pairs shared about 3 landings a day by the slug's cksum, so none reached the promotion bar's
# sample (agy:neon fix/s at rated 4 of 10, landed 3 of 5) and no pair was ever promoted (ar-10652).
@test "a trainee row of a class goes to the harness's pair nearest the bar's sample there; past the bar, or in another class, the slug picks" {
  trainee_ready
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"},{"harness":"gotrain","model":"kimi"}],"points":1,"reviewer":"opus","reviewer_model":"opus","sample":{"min_rated":10,"min_landed":5}}'
  agent-queue add --project game --slug tr-near --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  it=$(agent-queue show tr-near --json)
  # The slug's own pick (cksum, the candidates in lanes.yaml order); the leader is the other pair, so a pick by the slug alone fails.
  local models=(glm kimi) n cks lead
  n=$(( $(cksum <<<tr-near | cut -d' ' -f1) % 2 )); cks=${models[n]} lead=${models[1 - n]}
  LANE_RUNS="$SANDBOX/runs.jsonl" MATRIX=$HOME/.config/fleet-bench/matrix.json   # the sourced script read MATRIX before trainee_ready set it
  local ACCT_RC=1 ACCT_DIR='' PLACE_HOST='' ACCT_ROWS='{"accounts":[],"sources":[{"name":"go","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  # runs <model> <rated> <landed> [class]: that many rated trainee items of the pair on the lane's run log, the first <landed> approved.
  runs() { local i; for ((i = 0; i < $2; i++)); do
    jq -nc --arg m "$1" --arg c "${4:-fix/s}" --arg i "$1-$i" --arg o "$([ "$i" -lt "$3" ] && echo ok || echo redo)" \
      '{ts: "2026-12-20T10:00:00+00:00", lane: "trainee", class: $c, harness: "gotrain", ran: $m, item: $i, task: "t", outcome: $o}'
  done >> "$LANE_RUNS"; }
  # offered <class> <model>: a new pass (each reads the log once) routes the row of <class> to gotrain on <model>.
  offered() {
    TRAINEE_CONF=''
    route_place "$it" "{\"class\":\"$1\",\"candidates\":[{\"harness\":\"claude\",\"model\":\"sonnet\",\"fit\":0}],\"direct\":[],\"held\":[]}" || fail "refused: $ROUTE_WHY"
    assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" "gotrain $2"
  }
  : > "$LANE_RUNS"; runs "$lead" 4 3; runs "$cks" 1 0
  offered fix/s "$lead"
  # A row of another class, where neither pair has a run, keeps the slug's pick.
  offered feat/s "$cks"
  # The leader reaches the sample (10 rated, 5 landed): the other pair, still short of it, takes the class's rows.
  : > "$LANE_RUNS"; runs "$lead" 10 5; runs "$cks" 1 0
  offered fix/s "$cks"
  # Negative control: 10 rated with 4 landed is still short of the sample, so the leader keeps the rows.
  : > "$LANE_RUNS"; runs "$lead" 10 4; runs "$cks" 1 0
  offered fix/s "$lead"
  # Every pair past the sample: the slug picks again, so a held rate starves no pair.
  : > "$LANE_RUNS"; runs "$lead" 12 6; runs "$cks" 10 5
  offered fix/s "$cks"
}
