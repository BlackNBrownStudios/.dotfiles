#!/usr/bin/env bats
# fleet-dispatch, how picks rank, size, and the briefs an item starts with.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 58 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

# faulted: as ranked, for a row the feed ranks as a fault (its `fault` bit, notes-cli Rank::fault). It lives in
# this file, not common.bash, so the fail-before run on the base fails on the label, not on a missing helper.
faulted() { ranked "$@"; sed -i '$s/}$/,"fault":true}/' "$NOTES_FIXTURE/board.rows"; }

@test "candidates: a live dispatched session does not hold its project" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  started_item other-work lab:game-agent-3 run
  printf 'game-agent-3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output")" 'fix crash'
}

@test "candidates: an untagged worker takes untagged rows of either lane in any project, at its own tier" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  board_workers
  row game agent 'plain' '- [ ] plain #high'
  row game agent 'tier one' '- [ ] tier one #tier/1'
  row game agent 'tier three' '- [ ] tier three #tier/3'
  row game agent 'ci: a gate' '- [ ] ci: a gate'
  row game agent 'someone else' '- [ ] someone else #worker/night'
  row game human 'human sheet' '- [ ] human sheet'
  row app agent 'other project' '- [ ] other project'

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.worker)/\(.tier)"' <<<"$output" | paste -sd,)" 'human sheet=board/2,plain=board/2,tier one=board/1,other project=board/2'
}

@test "candidates: the board worker takes the human sheet's untagged rows at their tier; an assigned one keeps its own worker (ar-7225)" {
  project game beta "$SANDBOX/repos/game"
  board_workers
  row game human 'plain' '- [ ] plain'
  row game human 'tier only' '- [ ] tier only #tier/1'
  row game human 'assigned' "- [ ] assigned $T"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.key)=\(.worker)/\(.tier)"' <<<"$output" | paste -sd,)" 'plain=board/2,tier only=board/1,assigned=fleet/1'
}

@test "the shipped registry: requested, then the human's assignments, then every project's board, both lanes, never tier 3" {
  export DISPATCH_WORKERS="$REPO_ROOT/.config/fleet-dispatch/workers.json"
  project unity-core-playground beta "$SANDBOX/repos/game"
  project platform prod "$SANDBOX/repos/app"
  row unity-core-playground agent 'an ask' '- [ ] an ask #requested #worker/requested #tier/2'
  row unity-core-playground agent 'assigned' "- [ ] assigned $T"
  row unity-core-playground agent 'plain' '- [ ] plain'
  row unity-core-playground agent 'tier three' '- [ ] tier three #tier/3'
  row unity-core-playground human 'human plain' '- [ ] human plain'
  row platform agent 'platform plain' '- [ ] platform plain'
  run cmd_candidates
  assert_equal "$(jq -sr 'sort_by(.wrank) | map("\(.key)=\(.worker)") | join(",")' <<<"$output")" 'an ask=requested,assigned=fleet,human plain=board,plain=board,platform plain=board'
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

@test "picks: only S or M, clear, agent-only dispatch verdicts, several per project, sooner feed rank then prod first" {
  c() { jq -cn --arg p "$1" --arg s "$2" --arg k "$3" --argjson fr "$4" \
        '{profile: "bnb", project: $p, stage: $s, owner: "human", key: $k, frank: $fr, tier: 1, line: ""}'; }
  cands=$(c alpha1 alpha a 0; c beta1 beta b 1; c beta1 beta b2 1; c prod1 prod p 1; c skipme prod s 0; c big prod L 0)
  verdict alpha1 human a dispatch
  verdict beta1 human b dispatch
  verdict beta1 human b2 dispatch
  verdict prod1 human p dispatch
  verdict skipme human s skip
  verdict big human L dispatch L        # a dispatch verdict on a large row still does not launch

  run picks "$cands" 4
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd' ')" 'a p b b2'
}

@test "picks: a medium row launches" {
  verdict game human k dispatch M
  run picks '{"project":"game","stage":"beta","owner":"human","key":"k","prio":1,"tier":1,"line":""}' 1
  assert_equal "$(jq -r .key <<<"$output")" k
}

@test "picks: never two on one area in a pass, the sooner feed rank wins, whatever the case" {
  cands=$(c_area low 3; c_area top 0; c_area other 3)
  verdict game agent low dispatch S 1 wilds
  verdict game agent top dispatch S 1 Wilds
  verdict game agent other dispatch S 1 skyline
  run picks "$cands" 3
  assert_equal "$(jq -r .key <<<"$output" | paste -sd' ')" 'top other'
}

@test "picks: a row waits on no queue item: an item on its area does not hold it, the file rule decides at the queue (ar-10415)" {
  verdict game agent k dispatch S 1 wilds
  started_item other-work lab:game-agent-3 run wilds
  run picks "$(c_area k 1)" 1
  assert_equal "$(jq -r .key <<<"$output")" k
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

@test "runnable: of two queued items naming one file the first goes and the second waits on it; items on disjoint files both start (ar-10415)" {
  task_item first '' queued agent-runtime 'edit lib/a.sh'
  task_item second '' queued agent-runtime 'edit lib/a.sh and lib/b.sh'
  task_item third '' queued agent-runtime 'edit lib/c.sh'
  run runnable
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'first,third'
  run runnable_held
  assert_equal "$(jq -r '"\(.slug) by \(.held.by)"' <<<"$output")" 'second by first'
}

@test "runnable: a started item holds the paths its own task names before it has changed a file, an extensionless script under two directories among them; a validate item names none (ar-10415)" {
  task_item early '' running agent-runtime 'edit .local/bin/agent-land and lib/a.sh'
  task_item dup '' queued agent-runtime 'fix .local/bin/agent-land'
  task_item same '' queued agent-runtime 'fix lib/a.sh'
  task_item val '' queued agent-runtime 'validate fix lib/a.sh'
  # A validate item names its author, closed ok: one with no after: is dead (ar-10087).
  started_item author '' '' '' '' done/2026-11-03 agent-runtime
  sed -i '/^---$/i status: ok' "$AGENT_QUEUE_DIR"/done/2026-11-03/*-author.md
  sed -i '/^---$/i tags: validate\nreview_pr: o/x#3\nafter: author' "$AGENT_QUEUE_DIR"/queued/*-val.md
  task_item shallow '' queued agent-runtime 'fix agent-runtime/deploy and/or lib/b'
  run runnable
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'shallow,val'
  run runnable_held
  assert_equal "$(jq -r '"\(.slug) \(.held.by) \(.held.lock)"' <<<"$output" | sort)" "$(printf 'dup early agent-runtime:.local/bin/agent-land\nsame early agent-runtime:lib/a.sh')"
}

# 2026-12-19 (ar-10654): the gate tag #at/2026-12-19/0600 read as a path of two directories, so two rows gated on one hour held
# the same lock and one waited on the other.
@test "runnable: gate tags and their untagged forms name no file, so two items on one #at hour both start (ar-10654)" {
  task_item one '' queued agent-runtime 'fix a #at/2026-12-19/0600'
  task_item two '' queued agent-runtime 'fix b #at/2026-12-19/0600 #ask/ar-1/go #pr/o/x/31 and (#at/1), pr/o/x/3 and at/2026-12-19/0600'
  # NEGATIVE CONTROL: a real path beside the tags is still a lock, and a tag glued to a path leaves the path.
  task_item real1 '' queued agent-runtime 'edit lib/a.sh #at/2026-12-19/0600'
  task_item real2 '' queued agent-runtime 'edit lib/a.sh#L10 #ask/ar-1/go'
  task_item dir1 '' queued agent-runtime 'edit ask/x/due.rs and after/plugin/y.lua'
  task_item dir2 '' queued agent-runtime 'fix after/plugin/y.lua'
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'dir1,one,real1,two'
  run runnable_held
  assert_equal "$(jq -r '"\(.slug) \(.held.by) \(.held.lock)"' <<<"$output" | sort)" "$(printf 'dir2 dir1 agent-runtime:after/plugin/y.lua\nreal2 real1 agent-runtime:lib/a.sh')"
}

@test "lock_holders: an item with a PR open holds the PR's files, read once for the cache lifetime; an unreadable list holds nothing (ar-10415)" {
  stub_pr_files "echo \"\$1 \$2\" >> '$SANDBOX/prfiles.calls'; case \$2 in 4) printf 'lib/a.sh\nlib/Z.sh\n' ;; *) exit 1 ;; esac"
  started_item prlive '' '' '' '' running agent-runtime
  sed -i '/^---$/i open_pr: o/x#4' "$AGENT_QUEUE_DIR"/running/*-prlive.md
  started_item prbad '' '' '' '' running agent-runtime
  sed -i '/^---$/i open_pr: o/x#5' "$AGENT_QUEUE_DIR"/running/*-prbad.md
  run lock_holders
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd' ')" "$(printf 'prlive\tagent-runtime:lib/a.sh prlive\tagent-runtime:lib/z.sh')"
  run lock_holders
  assert_equal "$(wc -l < "$SANDBOX/prfiles.calls")" 2
}

# 2026-12-21 (ar-11164): 8 of 15 false waits were on a path the holder's task named and its PR never changed.
@test "runnable: an item in review or with a PR open holds what it changes, not a path its task only names, so work on that path starts (ar-11164)" {
  stub_pr_files "printf 'lib/pr%s.sh\n' \"\$2\""
  task_item inreview '' review agent-runtime 'fix lib/pr1.sh, seen in docs/one.md'
  sed -i '/^---$/i pr: o/x#1' "$AGENT_QUEUE_DIR"/review/*-inreview.md
  worktree_changing pushed-wt lib/unpushed.sh
  task_item pushed lab:pushed-wt running agent-runtime 'fix lib/pr2.sh, seen in docs/two.md'
  sed -i '/^---$/i open_pr: o/x#2' "$AGENT_QUEUE_DIR"/running/*-pushed.md
  worktree_changing nopr-wt lib/own.sh
  task_item nopr lab:nopr-wt review agent-runtime 'look at docs/three.md'
  # NEGATIVE CONTROL: a running item with no PR yet holds what its task names.
  task_item early '' running agent-runtime 'fix docs/four.md'
  run lock_holders
  assert_success
  assert_equal "$(cut -d: -f2 <<<"$output" | sort | paste -sd' ')" 'docs/four.md lib/own.sh lib/pr1.sh lib/pr2.sh lib/unpushed.sh'
  local n
  for n in one two three four; do task_item "$n" '' queued agent-runtime "edit docs/$n.md"; done
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'one,three,two'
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

# 2026-12-21 (ar-11100): the lists sat in the synced store, two hosts rewrote one wt-<name>, and the merge conflict
# stopped hp-victus's sync for over four hours.
@test "lock_holders: the file lists it keeps are this machine's, so a read writes nothing in the synced store (ar-11100)" {
  stub_pr_files "printf 'lib/pr.sh\n'"
  worktree_changing live-wt lib/a.sh
  task_item live lab:live-wt running agent-runtime 'tidy'
  started_item prlive '' '' '' '' running agent-runtime
  sed -i '/^---$/i open_pr: o/x#4' "$AGENT_QUEUE_DIR"/running/*-prlive.md
  run lock_holders
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd' ')" "$(printf 'live\tagent-runtime:lib/a.sh prlive\tagent-runtime:lib/pr.sh')"
  assert_equal "$(find "$FLEET_DISPATCH_DIR" -type f 2>/dev/null)" ''
  # NEGATIVE CONTROL: both lists were kept, in the machine's own state.
  assert_equal "$(find "$HOME/.local/state/agentctl/dispatch/lock-files" -type f -printf '%f\n' | sort | paste -sd' ')" 'prl-o_x_4 wt-live-wt-1793491200'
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

@test "runnable: the checks a merge leaves run one at a time on its own key, its steps after its apply, a project's applies one at a time, beside any code change (#6099)" {
  # merge 1: one step running, its second step waits on it
  started_item after-deploy-1-aaaaaaa-dotfiles '' '' deploy '' running agent-runtime
  started_item after-deploy-1-bbbbbbb-dotfiles '' '' deploy '' queued agent-runtime
  # merge 2: its step starts though a code change is running
  started_item change '' '' deploy '' running agent-runtime
  started_item after-deploy-2-ccccccc-dotfiles '' '' deploy '' queued agent-runtime
  # merge 3: its apply runs, so its step waits, and merge 4's apply waits on the project's applies
  started_item after-merge-abc1234-3-dotfiles '' '' deploy '' running agent-runtime
  started_item after-deploy-3-ddddddd-dotfiles '' '' deploy '' queued agent-runtime
  started_item after-merge-abc1234-4-dotfiles '' '' deploy '' queued agent-runtime
  sed -i '/^---$/i type: check' "$AGENT_QUEUE_DIR"/{running,queued}/*-after-*.md
  sed -i '/^---$/i type: fix' "$AGENT_QUEUE_DIR"/running/*-change.md
  run lock_holders
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd' ')" "$(printf '%s\t%s ' after-deploy-1-aaaaaaa-dotfiles agent-runtime/deploy-pr-1 after-merge-abc1234-3-dotfiles agent-runtime/after-merge after-merge-abc1234-3-dotfiles agent-runtime/deploy-pr-3 | sed 's/ $//')"
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | paste -sd,)" 'after-deploy-2-ccccccc-dotfiles'
  run runnable_held
  assert_success
  assert_equal "$(jq -r '"\(.slug) \(.held.lock)"' <<<"$output" | sort | paste -sd,)" 'after-deploy-1-bbbbbbb-dotfiles agent-runtime/deploy-pr-1,after-deploy-3-ddddddd-dotfiles agent-runtime/deploy-pr-3,after-merge-abc1234-4-dotfiles agent-runtime/after-merge'
}

@test "picks: a row that names a game starts, stamped with that game, not the system word of its prefix" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/repos/game/Assets/Games/ShapeCity" "$SANDBOX/repos/game/Assets/Games/DodginBalls" "$SANDBOX/repos/game/Assets/Games/Vehicles3D"
  ct() { jq -cn --arg k "$1" --arg t "$2" --arg r "$SANDBOX/repos/game" '{profile: "bnb", project: "game", repo: $r, stage: "beta", owner: "agent", key: $k, frank: 1, tier: 2, line: "", text: $t}'; }
  local k
  for k in dodge shape cars; do verdict game agent "$k" dispatch S 1 gameplay; done
  run picks "$(ct dodge '- [ ] fix(gameplay): DodginBalls bots miss'; ct shape '- [ ] fix(gameplay): ShapeCity bots throw'; ct cars '- [ ] fix(gameplay): vehicles3d wheels <!-- id:x -->')" 3
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd' ')" 'cars dodge shape'
  assert_equal "$(jq -r .area <<<"$output" | sort | paste -sd' ')" 'dodginballs shapecity vehicles3d'
}

@test "picks: a verdict naming no area does not launch" {
  verdict game agent k dispatch S 1 ''
  run picks "$(c_area k 1)" 1
  assert_output ''
}

@test "picks: at one feed rank, an ask outranks a row of a later worker" {
  c() { jq -cn --arg k "$1" --argjson w "$2" --argjson fr "$3" '{project: "game", stage: "beta", owner: "agent", key: $k, wrank: $w, frank: $fr, tier: 2, line: ""}'; }
  cands=$(c urgent 2 5; c theask 0 5)
  verdict game agent urgent dispatch
  verdict game agent theask dispatch
  run picks "$cands" 1
  assert_equal "$(jq -r .key <<<"$output")" theask
  # On one area too: the ask keeps the area, and the urgent row waits.
  verdict game agent urgent dispatch S 1 wilds
  verdict game agent theask dispatch S 1 wilds
  run picks "$cands" 2
  assert_equal "$(jq -r .key <<<"$output" | paste -sd' ')" theask
}

# pr_files_stub -- every PR lists one file of its own, src/<repo>_<N>.c, so the item holding it is the one a test names.
# shellcheck disable=SC2016 # the stub's own arguments
pr_files_stub() { stub_pr_files 'printf "src/%s_%s.c\n" "${1#*/}" "$2"'; }
holders() { lock_holders | cut -f1 | sort -u | paste -sd' '; }

@test "lock_holders: a red item reap holds in review for its watch, every PR merged, holds nothing; any other still does (ar-8064)" {
  pr_files_stub
  # review_item <slug> <pr> <merged> [partial] [marker title] [state] [marker date] -- the marker is reap's $DIR/stuck/<slug>
  review_item() {
    started_item "$1" "lab:game-$1" run '' '' "${6:-review}"
    # open_pr: names the PRs a worktree-less item still holds files in (the file rule reads an open PR's list)
    sed -i -e "/^---\$/i pr: $2" -e "/^---\$/i open_pr: $2" -e "/^---\$/i merged: $3" -e "/^---\$/i partial: ${4:-}" "$AGENT_QUEUE_DIR/${6:-review}"/*-"$1".md
    [ "${6:-review}" != queued ] || sed -i '/^---$/i tags: ask:a1' "$AGENT_QUEUE_DIR/queued"/*-"$1".md
    [ -z "${5:-}" ] || { mkdir -p "$FLEET_DISPATCH_DIR/stuck"; printf '1 0\n%s\n' "$5" > "$FLEET_DISPATCH_DIR/stuck/$1"; }
    [ -z "${7:-}" ] || touch -d "$7" "$FLEET_DISPATCH_DIR/stuck/$1"
  }
  local red='fix(red): PR o/game#12 merged but the watch of red item still trips after 72h'
  review_item gone-merged 'o/game#12 o/core#3' 'aaa111 bbb222' '' "$red"
  review_item gone-half 'o/game#13 o/core#4' 'ccc333' '' "$red"
  review_item gone-partial 'o/game#14' 'ddd444' yes "$red"
  review_item live-merged 'o/game#15' 'eee555'
  review_item gone-nopr '' '' '' "$red"
  review_item other-marker 'o/game#16' 'fff666' '' 'chore(review): reap has not read agent-ask for 72h'
  review_item running-red 'o/game#17' 'abc777' '' "$red" running
  # A --repeat rerun keeps its slug: the old run's marker, older than this run's start, says nothing of it.
  review_item rerun-red 'o/game#18' 'abc888' '' "$red" review 2026-11-01
  run holders
  assert_success
  assert_equal "$output" 'gone-half gone-partial live-merged other-marker rerun-red running-red'
}

@test "lock_holders: a partial reap parked in review, its session gone and every PR landed, holds nothing, nor once it waits on its ask; any other still does (ar-9022, ar-9811)" {
  pr_files_stub
  # parked <slug> <pr> <open_pr> <landed_by> [marker title] [state] [marker date] -- the marker is reap's $DIR/stuck/<slug>
  parked() {
    [ -z "$2" ] || worktree_changing "game-$1" "src/$1.c"   # a landed PR locks nothing, so each holds by its own diff
    started_item "$1" "lab:game-$1" run '' '' "${6:-review}"
    sed -i -e "/^---\$/i pr: $2" -e "/^---\$/i open_pr: $3" -e "/^---\$/i landed_by: $4" -e "/^---\$/i partial: yes" \
      "$AGENT_QUEUE_DIR/${6:-review}"/*-"$1".md
    [ "${6:-review}" != queued ] || sed -i '/^---$/i tags: ask:a1' "$AGENT_QUEUE_DIR/queued"/*-"$1".md
    [ -z "${5:-}" ] || { mkdir -p "$FLEET_DISPATCH_DIR/stuck"; printf '1 0\n%s\n' "$5" > "$FLEET_DISPATCH_DIR/stuck/$1"; }
    [ -z "${7:-}" ] || touch -d "$7" "$FLEET_DISPATCH_DIR/stuck/$1"
  }
  local land='chore(land): o/core#3 o/game#12 merged as a partial and two runs ended without the final landing; land the rest or close it'
  # ucp-4319's shape: both PRs landed, one still named in open_pr:, refs in another case.
  parked gone-landed 'o/core#3 o/game#12' 'o/game#12' 's1=O/Core#3 s1=o/game#12' "$land"
  parked gone-rest 'o/core#4 o/game#13' '' 's1=o/core#4' "$land"
  parked gone-open 'o/game#14' 'o/game#15' 's1=o/game#14' "$land"
  parked live-landed 'o/game#16' '' 's1=o/game#16'
  parked gone-nopr '' '' '' "$land"
  parked red-marker 'o/game#17' '' 's1=o/game#17' 'fix(red): PR o/game#17 merged but the watch of red item still trips after 72h'
  parked running-landed 'o/game#18' '' 's1=o/game#18' "$land" running
  # A rerun keeps its slug: the old run's marker, older than this run's start, says nothing of it.
  parked rerun-landed 'o/game#19' '' 's1=o/game#19' "$land" review 2026-11-01
  # The parked-partial marker frees only a partial: a non-partial item it names still holds.
  parked whole-landed 'o/game#20' '' 's1=o/game#20' "$land"
  sed -i 's/^partial: yes$/partial: /' "$AGENT_QUEUE_DIR"/review/*-whole-landed.md
  # ar-9811: one that sat DISPATCH_ORPHAN_HOURS is held queued on reap's ask (its ask: tag), its marker gone: while that ask
  # holds it, it holds none, landed or not (ar-10408).
  parked asked-landed 'o/game#21' '' 's1=o/game#21' '' queued
  parked asked-rest 'o/game#22 o/game#23' '' 's1=o/game#22' '' queued
  run holders
  assert_success
  assert_equal "$output" 'gone-open gone-rest live-landed red-marker rerun-landed running-landed whole-landed'
}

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

@test "lock_holders: a queued item holds its files once a PR is open on it, unless a gate holds it; with none it holds nothing (ar-8361, ar-10408)" {
  pr_files_stub
  started_item queued-work '' '' '' '' queued
  started_item requeued-pr '' '' '' '' queued
  sed -i '/^---$/i open_pr: o/game#21' "$AGENT_QUEUE_DIR"/queued/*-requeued-pr.md
  # ar-10103's shape: requeued with its PR, then parked on a gate (here an after: that never closed): it holds nothing.
  started_item parked-pr '' '' '' '' queued
  sed -i -e '/^---$/i pr: o/game#22' -e '/^---$/i after: never-done' "$AGENT_QUEUE_DIR"/queued/*-parked-pr.md
  run holders
  assert_equal "$output" 'requeued-pr'
  # Its gate gone, it holds its files again.
  sed -i '/^after: never-done$/d' "$AGENT_QUEUE_DIR"/queued/*-parked-pr.md
  run holders
  assert_equal "$output" 'parked-pr requeued-pr'
}

@test "suggest: every open agent row and each human row a worker takes, auto or not, with its verdict; it never judges" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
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
  assert_output "auto  unjudged  game game human  [fleet, #normal, beta]
auto  dispatch  game game judged  [fleet, #high, beta]
auto  dispatch  game game busy  [fleet, #normal, beta]
auto  unjudged  game game new  [fleet, #normal, beta]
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

@test "suggest: each row no worker takes names why: an off project, the tier-3 gate's skip word, a tier-3 row in any project, no worker on its lane, size, the judge" {
  echo '{"board": {"max_tier": 2, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  export DISPATCH_OFF_PROJECTS=app
  project game beta "$SANDBOX/repos/game"
  project app alpha "$SANDBOX/repos/app"
  mkdir -p "$SANDBOX/repos/night"
  project night alpha "$SANDBOX/repos/night"
  row app agent 'app row' "- [ ] app row"
  row app agent 'app low' "- [ ] app low #tier/1"
  row night agent 'night sudo' "- [ ] chore(box): run it with sudo #tier/3"
  row night agent 'night plain' "- [ ] chore(box): tidy the docs"
  row game agent 'game ci' "- [ ] ci(game): the runner pool #tier/3"
  row game agent 'game big' "- [ ] feat(game): a whole new mode #size/l"
  row game agent 'game skip' "- [ ] feat(game): a skipped one"
  verdict game agent 'game skip' skip
  run cmd_suggest --json
  assert_success
  b() { jq -r --arg k "$1" 'select(.key == $k) | .blocked | join("; ")' <<<"$output"; }
  # Stage decides: every row of a project at dev or later has a worker, but an off project's; a
  # tier-3 row of any of them is the gate's, unless a skip word keeps it with the human.
  assert_equal "$(b 'app row')" 'no worker covers app: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
  assert_equal "$(b 'app low')" 'no worker covers app: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
  assert_equal "$(b 'night sudo')" 'tier3 skip: sudo'
  assert_equal "$(b 'night plain')" ''
  assert_equal "$(jq -r 'select(.key == "night plain") | .worker' <<<"$output")" board
  assert_equal "$(b 'game ci')" 'tier3 only: the tier-3 gate takes it'
  assert_equal "$(b 'game big')" 'size/l: too big for a pick'
  assert_equal "$(b 'game skip')" 'judge: skip, r'
  # active: no repo here has a commit, so a row nobody takes is never marked worked on today.
  assert_equal "$(jq -r 'select(.key == "app row") | .active' <<<"$output")" false
  # With no untagged worker on the agent lane, an untiered row is the tier-3 gate's, and a tier-1 one has no path.
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  assert_equal "$(walk_of '- [ ] chore(box): tidy the docs')" '|tier3 only: no day worker reads the agent lane|'
  assert_equal "$(walk_of '- [ ] chore(box): tidy the docs #tier/1')" '|no untagged worker reads the agent lane|'
}

# The human-merge list reads a row's kind and tags, never its words: title words held about 60 rows of agent work
# that named auth, prod or sudo in passing (plan show-me-all-347-keen-karp P5, ar-10077).
@test "t3 skip: #needs/human-merge keeps a row from every worker at any tier; a title word holds only through skip_words, and not with it off; a kind the list names holds" {
  echo '{"board": {"max_tier": 2, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token #needs/human-merge')" '|tier3 skip: #needs/human-merge|'
  # NEGATIVE CONTROL: the same row without the tag goes to the untagged worker
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token')" 'board||'
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token #NEEDS/Human-Merge <!-- id:x-1 -->')" '|tier3 skip: #NEEDS/Human-Merge|'
  # read as tag_of reads a tag: one closing a sentence or in parentheses is still the tag
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token, see #needs/human-merge.')" '|tier3 skip: #needs/human-merge|'
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token (#needs/human-merge)')" '|tier3 skip: #needs/human-merge|'
  assert_equal "$(walk_of '- [ ] fix(box): rotate the token #tier/3 #needs/human-merge')" '|tier3 skip: #needs/human-merge|'
  # a title word, held on the tier-3 path while skip_words is on (auth-pr may let it through) and not with it off; a word in the id comment never
  assert_equal "$(walk_of '- [ ] chore(box): run it with sudo #tier/3')" '|tier3 skip: sudo|tier3 only: the tier-3 gate takes it under auth-pr, as a PR the human merges'
  assert_equal "$(DISPATCH_T3_SKIP_WORDS='' walk_of '- [ ] chore(box): run it with sudo #tier/3')" '|tier3 only: the tier-3 gate takes it|'
  assert_equal "$(walk_of '- [ ] chore(box): tidy it #tier/3 <!-- id:x-2 sudo #needs/human-merge -->')" '|tier3 only: the tier-3 gate takes it|'
  # a tag-shaped word that is not the tag does not match: the list anchors each tag whole
  assert_equal "$(walk_of '- [ ] chore(box): tidy it #tier/3 #needs/human-mergeish')" '|tier3 only: the tier-3 gate takes it|'
  # a kind the list names, as kind/<kind>
  assert_equal "$(DISPATCH_T3_SKIP='^#needs/human-merge$|^kind/release$' walk_of '- [ ] release(box): ship v1 #tier/3')" '|tier3 skip: kind/release|'
}

@test "rank: a cleanup kind (kinds.json) of an AI system outranks the rest of its bucket; a feature, docs or an adding refactor there, or a fix elsewhere, does not" {
  echo '{"personal": {"max_tier": 2, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  export DISPATCH_CLEANUP_PROJECTS="app"
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game agent 'game fix' "- [ ] fix(game): the score is wrong #urgent"
  row app agent 'app feat' "- [ ] feat(app): a new page #urgent"
  row app agent 'app fix' "- [ ] fix(app): the sweep never retries #low"
  row app agent 'app stale' "- [ ] chore(app): prune the stale cache #low"
  row app agent 'app docs' "- [ ] docs(app): explain the sweep #urgent"
  row app agent 'app split' "- [ ] refactor(app): split the loader #urgent"
  row app agent 'app delete' "- [ ] refactor(app): delete the old loader #low"
  for k in 'game fix' 'app feat' 'app docs' 'app split'; do ranked "${k%% *}" agent "$k" "$(fk 3 0 1)"; done
  for k in 'app stale' 'app delete'; do ranked app agent "$k" "$(fk 3 2 1)"; done
  faulted app agent 'app fix' "$(fk 3 2 1)"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd' ')" 'app fix app stale app delete game fix app feat app docs app split'
  assert_equal "$(jq -r 'select(.key == "app fix") | .why' <<<"$output")" 'cleanup, personal, #low, fault, beta'
  assert_equal "$(jq -r 'select(.key == "game fix") | .cleanup' <<<"$output")" 1
  # Empty scope turns it off: back to the feed rank.
  DISPATCH_CLEANUP_PROJECTS="" run cmd_suggest --json
  assert_equal "$(jq -r .key <<<"$output" | paste -sd' ')" 'game fix app feat app docs app split app fix app stale app delete'
}

@test "rank: a #requested row goes first, then cleanup, then the feed rank; why names due and #requested, and a lookalike tag is not #requested" {
  c() { jq -cn --arg k "$1" --argjson fr "$2" --argjson cl "$3" --arg t "$4" --argjson pr "$5" \
    '{key: $k, wrank: 0, prio: $pr, frank: $fr, cleanup: $cl, stage: "beta", text: "- [ ] \($k) \($t)"}' | dispatch_store rank-fields --today 2026-11-05; }
  cands=$(c urgent "$(fk 3 0 1)" 1 '#urgent' 0; c cleanup "$(fk 3 2 1)" 0 '#low' 3; c asked "$(fk 3 2 0)" 1 '#low #requested' 3
    c due "$(fk 1 1 1)" 1 '#high #due1105' 1; c lookalike "$(fk 3 1 1)" 1 '#requested-ish' 1)
  run jq -sr "$RANK_JQ"'rank | map(.key) | join(" ")' <<<"$cands"
  assert_output 'asked cleanup due urgent lookalike'
  run jq -sr "$RANK_JQ"'rank[] | select(.key == "asked") | .why' <<<"$cands"
  assert_output 'requested, #low, beta'
  run jq -sr "$RANK_JQ"'rank[] | select(.key == "due") | .why' <<<"$cands"
  assert_output 'due today, #high, beta'
  run jq -sr "$RANK_JQ"'rank[] | select(.key == "lookalike") | .why' <<<"$cands"
  assert_output '#high, beta'
  run jq -sr "$RANK_JQ"'rank[] | select(.key == "cleanup") | .why' <<<"$cands"
  assert_output --regexp '^cleanup, '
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

@test "rank: the feed rank (due, priority, age) orders every project's rows, each named in why; a focus project ranks nothing" {
  export DISPATCH_TODAY=2026-11-05
  project game beta "$SANDBOX/repos/game"
  focus_on game
  project app alpha "$SANDBOX/repos/app"
  row app agent 'app urgent' "- [ ] app urgent #urgent $T"
  row app agent 'app due' "- [ ] app due #due1105 $T"
  row game agent 'game low' "- [ ] game low #low $T #c1101"
  row game agent 'game high new' "- [ ] game high new #high $T #c1104"
  row game agent 'game high' "- [ ] game high #high $T #c1020"
  ranked app agent 'app urgent' "$(fk 3 0 1)"
  ranked app agent 'app due' "$(fk 1 1 1)"
  ranked game agent 'game low' "$(fk 3 2 1 2026-11-01)"
  ranked game agent 'game high new' "$(fk 3 1 1 2026-11-04)"
  ranked game agent 'game high' "$(fk 3 1 1 2026-10-20)"
  run cmd_candidates
  assert_success
  run jq -sr "$RANK_JQ"'rank[] | "\(.key): \(.why)"' <<<"$output"
  assert_output "app due: due today, fleet, #normal, alpha
app urgent: fleet, #urgent, alpha
game high: fleet, #high, beta, 16d old
game high new: fleet, #high, beta, 1d old
game low: fleet, #low, beta, 4d old"
}

@test "rank: at one feed rank, the order is worker, then stage; the row's own tags decide nothing" {
  c() { jq -cn --arg k "$1" --argjson w "$2" --argjson pr "$3" --arg st "$4" \
    '{key: $k, wrank: $w, prio: $pr, frank: 21000000, stage: $st, text: "- [ ] \($k)"}' | dispatch_store rank-fields --today 2026-11-05; }
  cands=$(c alpha-urgent 1 0 alpha; c prod-high 1 1 prod; c beta-high 1 1 beta; c asked 0 2 alpha)
  run jq -sr "$RANK_JQ"'rank | map(.key) | join(" ")' <<<"$cands"
  assert_output 'asked prod-high beta-high alpha-urgent'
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
}

@test "rank: a fault of any kind goes before a non-fault of its priority, and why calls it a fault from the feed's bit alone" {
  export DISPATCH_TODAY=2026-11-05
  project game beta "$SANDBOX/repos/game"
  row game agent 'game feat' "- [ ] feat(game): a new mode #high $T #c1104"
  row game agent 'game fix' "- [ ] fix(game): the score is wrong #high $T #c1104"
  row game agent 'game hole' "- [ ] chore(game): close the open port #high #why/access-hole $T #c1104"
  row game agent 'game unmarked fix' "- [ ] fix(game): the timer drifts #high $T #c1104"
  row game agent 'game urgent feat' "- [ ] feat(game): the menu #urgent $T #c1104"
  # Feed ranks as notes-cli Rank::key prints them, with no due date and day 20761 (2026-11-04): a #high
  # fault 53, a #high non-fault 55, an #urgent non-fault 51 (the live board's hc-1853 reads 53020794).
  local plain=55020761 fault=53020761
  ranked game agent 'game feat' "$plain"
  faulted game agent 'game fix' "$fault"
  faulted game agent 'game hole' "$fault"
  # Negative control: a fix row the feed does not mark as a fault reads no label, whatever its kind.
  ranked game agent 'game unmarked fix' "$plain"
  ranked game agent 'game urgent feat' 51020761
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'game urgent feat,game fix,game hole,game unmarked fix,game feat'
  assert_equal "$(jq -r 'select(.key == "game fix") | .why' <<<"$output")" 'fleet, #high, fault, beta, 1d old'
  assert_equal "$(jq -r 'select(.key == "game hole") | .why' <<<"$output")" 'fleet, #high, fault, beta, 1d old'
  assert_equal "$(jq -r 'select(.key == "game unmarked fix") | .why' <<<"$output")" 'fleet, #high, beta, 1d old'
  assert_equal "$(jq -r 'select(.key == "game feat") | .why' <<<"$output")" 'fleet, #high, beta, 1d old'
}

@test "rank: a row with no priority tag, which the feed ranks as #normal, reads as #normal in why and priority" {
  export DISPATCH_TODAY=2026-11-05
  project game beta "$SANDBOX/repos/game"
  row game agent 'game high' "- [ ] game high #high $T #c1104"
  row game agent 'game bare' "- [ ] game bare $T #c1001"
  row game agent 'game low' "- [ ] game low #low $T #c0901"
  ranked game agent 'game high' "$(fk 3 1 1 2026-11-04)"
  ranked game agent 'game bare' "$(fk 3 1 1 2026-10-01)"
  ranked game agent 'game low' "$(fk 3 2 1 2026-09-01)"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'game bare,game high,game low'
  assert_equal "$(jq -r 'select(.key == "game bare") | "\(.why) \(.priority)"' <<<"$output")" 'fleet, #normal, beta, 35d old normal'
}

@test "rank: a row the feed aims at its project's target ranks by the feed and its why says release due; its own sooner #due wins" {
  export DISPATCH_TODAY=2026-11-05
  project game beta "$SANDBOX/repos/game"
  row game agent 'game plain' "- [ ] game plain $T #c1001"
  row game agent 'game aimed' "- [ ] game aimed $T #c1002"
  ranked game agent 'game plain' "$(fk 3 1 1 2026-10-01)"
  # notes-cli puts the aimed row in the due-soon bucket from the Target: day and says so in release_due.
  board_row game agent 'game aimed' '[]' '[]' "$(fk 2 1 1 2026-10-02)"
  sed -i '$s/}$/,"release_due":"2026-11-06"}/' "$NOTES_FIXTURE/board.rows"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'game aimed,game plain'
  assert_equal "$(jq -r 'select(.key == "game aimed") | .why' <<<"$output")" 'release due in 1d, fleet, #normal, beta, 34d old'
  # Its own #due today is sooner than the target: the why names the row's own date.
  why() { jq -cn '{text: "- [ ] x #due1105", release_due: "2026-11-06", prio: 1, stage: "beta"}' | dispatch_store rank-fields --today 2026-11-05 | jq -r .why; }
  run why
  assert_output 'due today, #high, beta'
}

@test "rank: within a project the feed's rank decides, even against the row's own tags; a row the feed does not rank goes last" {
  export DISPATCH_TODAY=2026-11-05
  project game beta "$SANDBOX/repos/game"
  row game agent 'game low' "- [ ] game low #low $T #c1104"
  row game agent 'game urgent' "- [ ] game urgent #urgent #due1105 $T #c1001"
  row game agent 'game unranked' "- [ ] game unranked #urgent #due1101 $T #c0901"
  # The feed puts the #low row first: dispatch reads that, it does not re-derive one from the tags.
  ranked game agent 'game low' 5
  ranked game agent 'game urgent' 7
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.frank)"' <<<"$output" | paste -sd,)" 'game low=5,game urgent=7,game unranked=null'
  # Negative control: swap the feed's ranks and the order follows them, text unchanged.
  : > "$NOTES_FIXTURE/board.rows"
  ranked game agent 'game low' 7
  ranked game agent 'game urgent' 5
  ranked game agent 'game unranked' 6
  run cmd_suggest --json
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'game urgent,game unranked,game low'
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
}

@test "size: a row's #size/ tag is its size: the judge reads it as given and picks trust it over the judge" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] small by tag #size/s $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] large by tag #size/l $T <!-- id:gm-2 -->"
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; echo "{\"verdicts\":[]}"'
  run judge "$(cmd_candidates)"   # an empty reply fails the pass; only the prompt matters here
  grep -qF '"key":"gm-1","text":"- [ ] small by tag #size/s #worker/fleet #tier/1 <!-- id:gm-1 -->","tier":1,"size":"S"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  : > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # The judge calls the small row L and the large one S: the tags win.
  verdict game agent gm-1 dispatch L 1 one
  verdict game agent gm-2 dispatch S 1 two
  run picks "$(VERDICTS=/dev/null cmd_candidates)" 2
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" gm-1
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "gm-2") | .blocked | join("; ")' <<<"$output")" 'size/l: too big for a pick'
  assert_equal "$(jq -r 'select(.key == "gm-1") | .size' <<<"$output")" S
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

# ar-10975: a failed walk-facts call recorded the verdict under an empty signature, which no row matches.
@test "size_back: a signature that cannot be read records no verdict, so the row is judged again" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] unsized $T <!-- id:gm-1 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"; : > "$VERDICTS"
  local cands v='{"project":"game","owner":"agent","key":"gm-1","size":"S","verdict":"dispatch","rule":"fits"}'
  cands=$(cmd_candidates)
  run store_fails walk-facts size_back "$cands" "$v"
  assert_output --partial 'the store could not read the facts of this row: - [ ] unsized'
  [ ! -s "$VERDICTS" ] || fail "a verdict was recorded: $(cat "$VERDICTS")"
  # Control: the same call with the store answering records it under the row's signature.
  run size_back "$cands" "$v"
  assert_success
  run jq -r '.key + " " + .line' "$VERDICTS"
  assert_output --regexp '^gm-1 [0-9a-f]{12}$'
}

@test "item_brief: an item held on an ask is told the human's answer, in the cloud brief too" {
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/game"
  printf 'id: d1\nquestion: which label?\nstatus: answered\nanswer: a\nanswered_by: human\noptions: a|b\noption_notes: accept it|write by hand\n' > "$AGENT_ASK_ROOT/game/d1.md"
  it() { jq -cn --arg t "$1" '{slug: "s", mode: "oneshot", title: "plain task", task: "plain task", tags: $t}'; }
  local line='The human already decided this in ask d1, so follow it: which label? Answer: a (accept it)'
  run item_brief "$(it 'ask:d1=a+b')"
  assert_line "$line"
  run item_brief "$(it 'ask:d1=a+b')" claude-cloud
  assert_line "$line"
  # Negative control: no ask tag, no such line.
  run item_brief "$(it '')"
  refute_output --partial 'already decided'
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
  held() { agent-queue list --json --state queued | jq -r 'select(.slug == "held") | .hold // ""'; }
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

@test "item_brief, fresh and resumed: the item's comments since its last run start reach turn 1, five at most" {
  resumable
  local c='[{"at":"2026-12-10T01:00:00Z","by":"human","text":"old"},{"at":"2026-12-10T03:00:00Z","by":"human","text":"keep the old flag"}]'
  it() { jq -cn --argjson c "$c" --arg x "$1" '{slug: "s", mode: "oneshot", title: "t", task: "plain task", tags: "", comments: $c} + ($x | fromjson)'; }
  # Never run: every comment.
  run item_brief "$(it '{}')"
  assert_line '  2026-12-10T01:00:00Z human: old'
  assert_line '  2026-12-10T03:00:00Z human: keep the old flag'
  # Requeued after a run that started at 02:00: only the comment after it, in the cloud brief and the resume brief too.
  run item_brief "$(it '{"first_started":"2026-12-10T02:00:00Z"}')"
  assert_line '  2026-12-10T03:00:00Z human: keep the old flag'
  refute_output --partial 'human: old'
  run item_brief "$(it '{"first_started":"2026-12-10T02:00:00Z"}')" claude-cloud
  assert_line '  2026-12-10T03:00:00Z human: keep the old flag'
  run item_brief "$(it '{"started":"2026-12-10T02:00:00Z","agent":"codex","sessions":"th-1"}')" codex
  assert_line --index 0 --partial 'Your last run on it'
  assert_line '  2026-12-10T03:00:00Z human: keep the old flag'
  refute_output --partial 'human: old'
  # A comment filed in the second the run started is kept (the cutoff is inclusive: a repeat beats a lost direction).
  run item_brief "$(it '{"started":"2026-12-10T03:00:00.500Z","agent":"codex","sessions":"th-1"}')" codex
  assert_line --index 0 --partial 'Your last run on it'
  assert_line '  2026-12-10T03:00:00Z human: keep the old flag'
  # Negative control: no comment after the start, or none at all, prints no heading.
  run item_brief "$(it '{"started":"2026-12-10T04:00:00Z","agent":"codex","sessions":"th-1"}')" codex
  assert_line --index 0 --partial 'Your last run on it'
  refute_output --partial 'Comments left'
  run item_brief "$(jq -c 'del(.comments)' <<<"$(it '{}')")"
  refute_output --partial 'Comments left'
  # Cap: the last five of seven.
  c=$(jq -cn '[range(1; 8) | {at: "2026-12-10T0\(.):00:00Z", by: "human", text: "n\(.)"}]')
  run item_brief "$(it '{}')"
  assert_line '  2026-12-10T07:00:00Z human: n7'
  assert_line '  2026-12-10T03:00:00Z human: n3'
  refute_output --partial 'human: n2'
}

@test "item_brief: a session starts on its kind's entry, by the item's type or its title's prefix; /one-shot otherwise" {
  jq '.fix.entry = "/fix-skill" | .design.entry = "/one-pager"' "$REPO_ROOT/.config/fleet-dispatch/kinds.json" > "$SANDBOX/kinds.json"
  export DISPATCH_KINDS="$SANDBOX/kinds.json"
  it() { jq -cn --arg t "$1" --arg ty "$2" '{slug: "s", mode: "oneshot", title: $t, task: $t} + (if $ty != "" then {type: $ty} else {} end)'; }
  run item_brief "$(it 'fix(game): the score' '')"
  assert_line --index 0 '/fix-skill fix(game): the score'
  run item_brief "$(it 'the score is wrong' design)"
  assert_line --index 0 '/one-pager the score is wrong'
  run item_brief "$(it 'feat(game): a mode' '')"
  assert_line --index 0 '/one-shot feat(game): a mode'
  run item_brief "$(it 'decide(game): which' '')"   # a kind with no entry
  assert_line --index 0 '/one-shot decide(game): which'
  run item_brief "$(it 'plain task' '')"
  assert_line --index 0 '/one-shot plain task'
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$(it 'fix(game): the score' '')" opencode
  assert_line --index 0 'Read ~/.claude/skills/fix-skill/SKILL.md and follow it for this task:'
}

@test "item_brief: a repo whose canonical forge is Forgejo merges with agent-land too, which lands it through that API (ar-1213)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  it='{"slug": "hc", "mode": "oneshot", "project": "game", "title": "fix(game): x", "task": "fix(game): x"}'
  run item_brief "$it"
  assert_output --partial 'Merge with agent-land <N> (AGENT_QUEUE_ITEM=hc is set)'
  # work a merged PR already did closes landed_by_other, not ok with no PR (ar-8838)
  assert_output --partial 'agent-queue move hc done --status ok --end landed_by_other --why "landed by <owner>/<repo>#N'
  refute_output --partial 'landing.md'
  echo '{"harnesses": {"codex": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$it" codex
  assert_output --partial 'Right after the PR opens, run: agent-queue set hc pr='
  assert_output --partial 'Run agent-land in the foreground'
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
  marked "$(trainee_batch_task trainee-batch-1 '{"slug": "s", "task": "x", "trainee": "trn"}')"
  # Negative control: the raw task alone is the human's words, unmarked.
  run marked "plain task"
  assert_failure
}

@test "item_brief: a doc+ask kind ends on a doc in the lab docs and an ask recorded on the item, never a PR" {
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  project game beta "$SANDBOX/repos/game"
  it='{"slug": "r", "mode": "oneshot", "project": "game", "title": "research(game): which engine", "task": "research(game): which engine", "type": "research", "row": "game:ar-9", "owner": "agent"}'
  run item_brief "$it"
  assert_line --index 0 '/deep-research-code research(game): which engine'
  assert_output --partial 'a research row: it ends on a doc and an ask, never a PR'
  assert_output --partial 'agent-queue set r report=<doc path> ask=<ask id>; notes ptask game --owner agent done "ar-9" --proof doc:<doc path>; agent-queue move r done --status ok'
  refute_output --partial 'Run agent-land in the foreground'
  refute_output --partial 'Item: r'
  # a code kind still lands a PR (negative control)
  run item_brief '{"slug": "f", "mode": "oneshot", "project": "game", "title": "fix(game): x", "task": "fix(game): x"}'
  assert_output --partial 'Merge with agent-land <N>'
  refute_output --partial 'report=<doc path>'
}

@test "item_brief: a proof kind (release) starts its skill and ends on live proof on the item and its row, never agent-land; its board rows dispatch by default" {
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  project game beta "$SANDBOX/repos/game"
  it='{"slug": "rel", "mode": "oneshot", "project": "game", "title": "release(steam): cut all 3pm, upload beta", "task": "release(steam): cut all 3pm, upload beta", "row": "game:ar-7", "owner": "agent"}'
  run item_brief "$it"
  assert_line --index 0 '/release release(steam): cut all 3pm, upload beta'
  assert_output --partial 'a release row: it ends on live proof, never a PR or agent-land'
  assert_output --partial 'agent-queue set rel note="<proof>"; notes ptask game --owner agent done "ar-7" --proof "<proof>"; agent-queue move rel done --status ok'
  assert_output --partial 'If a step needs a decision from the human'
  refute_output --partial 'Merge with agent-land'
  refute_output --partial 'Item: rel'
  # the kind comes from the item's type too, and with no row there is no row to close
  run item_brief '{"slug": "rel", "mode": "oneshot", "project": "game", "title": "ship the games", "task": "ship the games", "type": "release"}'
  assert_line --index 0 '/release ship the games'
  assert_output --partial 'agent-queue set rel note="<proof>"; agent-queue move rel done --status ok'
  refute_output --partial 'notes ptask'
  # a tier-3 item gets no merge gate: a release opens no PR
  run item_brief '{"slug": "rel", "mode": "oneshot", "project": "agent-runtime", "title": "release(steam): x", "task": "release(steam): x", "tags": "tier3"}'
  assert_line --index 0 '/release release(steam): x'
  refute_output --partial 'red-fix gate'
  # a headless harness gets no wind-down and no window to leave open
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief '{"slug": "rel", "mode": "oneshot", "project": "game", "title": "release(steam): x", "task": "release(steam): x"}' opencode
  assert_line --index 0 'Read ~/.claude/skills/release/SKILL.md and follow it for this task:'
  assert_output --partial 'agent-queue move rel done --status ok.'
  assert_output --partial 'agent-ask post --task rel (your recommendation in --recommend) and stop: reap puts the item back on its board row behind the ask'
  refute_output --partial 'wind-down'
  refute_output --partial 'only that step is blocked'
  # a release board row dispatches by default (ar-7792: /release never cuts, so CD ships it with no ask)
  # (switched off, it stays on the board: fleet_dispatch_run_gates_part2.bats "a kind that is off")
  assert_equal "$(jq -r .release.enabled "$DISPATCH_KINDS")" true
  # a trainee never takes one: a release ends on live proof its sandbox cannot reach
  assert_equal "$(jq -r .release.trainee "$DISPATCH_KINDS")" false
  # a feat item still starts /one-shot and lands a PR (negative control)
  run item_brief '{"slug": "f", "mode": "oneshot", "project": "game", "title": "feat(game): a mode", "task": "feat(game): a mode"}'
  assert_line --index 0 '/one-shot feat(game): a mode'
  assert_output --partial 'Merge with agent-land <N>'
  # no board row: reap fails a row-less item whose session is gone on its ask, so the window stays open
  assert_output --partial 'leaving this window open'
  refute_output --partial 'run /wind-down auto: the teardown'
  refute_output --partial 'note="<proof>"'
}
