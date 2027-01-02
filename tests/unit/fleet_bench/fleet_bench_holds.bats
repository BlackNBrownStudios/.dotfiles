#!/usr/bin/env bats
# fleet-bench, cleanup holds (src/fleet/src/bench/native/reds/hold.rs): the merge blamed when main goes red, fleet-liveness holds, and the hold rows triage keeps.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'

@test "triage: a ci hold row closes only while its merge is still in the window hold_reds reads" {
  hold_setup
  cleanup kept -3600 5 aaa11111 .local/bin/tool
  ci 1 success aaa11111 -3000
  board_row ' ' 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge kept (PR 5 at aaa11111): shell tests red'
  board_row ' ' 'fix(hold): ci-bbb22222-shell-tests went red after cleanup merge expired (PR 6 at bbb22222): shell tests red'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line 'retire: fix(hold): ci-aaa11111-shell-tests went red'
  refute_line 'retire: fix(hold): ci-bbb22222-shell-tests went red'
}

@test "triage: a repo that cannot be read keeps every hold row and still retires watch rows" {
  hold_setup
  watch drift OK -90000 normal
  cleanup kept -3600 5 aaa11111 .local/bin/tool
  ci 1 success aaa11111 -3000
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  board_row ' ' 'fix(hold): liveness-179 went red after cleanup merges kept (pr 5 at aaa11111)'
  for state in unsynced down; do
    touch "$GHD/$state"
    run "$SUBJECT_TRIAGE" triage --dry-run
    assert_line 'retire: check(watch): drift tripped since'
    refute_line 'retire: fix(hold): liveness-179 went red'
    rm "$GHD/$state"
  done
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line 'retire: fix(hold): liveness-179 went red'
}

@test "triage: a red whose failed log cannot be read keeps every hold row" {
  hold_setup
  cleanup before -7200 5 aaa11111 .local/bin/tool
  cleanup inrange -3600 6 bbb22222 .local/bin/other
  ci 1 success aaa11111 -7201; ci 2 failure bbb22222 -3601
  board_row ' ' 'fix(hold): ci-ccc33333-shell-tests went red after cleanup merge inrange (PR 6 at ccc33333): shell tests red'
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_line 'retire: fix(hold): ci-ccc33333-shell-tests went red'
  echo 'lint failed' > "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line 'retire: fix(hold): ci-ccc33333-shell-tests went red'
}

# hold_setup: the queue and watch stubs, a gh serving raw GitHub JSON through the real --jq, and
# a run ledger stand-in serving $GHD/runs (actions/runs rows on main) as `schedules-sync runs` rows
hold_setup() {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  GHD="$SANDBOX/gh"; mkdir -p "$GHD"; printf '[]' > "$GHD/runs"
  export SS_FIXTURE="$GHD"
  ss_script <<'SS'
D=$_dir
[ "$1" = repos ] && { cat "$D/repos"; exit; }   # the watched list; none: the hold ledger falls back to the repo and main
[ -e "$D/down" ] && exit 1
[ -e "$D/unsynced" ] && exit 3
[ "$1 $3 $4" = "runs --branch main" ] || exit 2
jq -c 'map({id, event, workflow: .name, path: "shell.yml", status, conclusion, sha: .head_sha, created_at})' "$D/runs"
SS
  { printf 'D=%q\n' "$GHD"; cat <<'GH'
[ -e "$D/down" ] && exit 1
case "$*" in
  "run view "*) cat "$D/log.$3" 2>/dev/null ;;
  *repos/o/r/commits/*) s=$*; s=${s##*commits/}; cat "$D/files.${s%%\?*}" ;;
  *repos/o/r/contents/*) f=$*; f=${f##*/contents/}; f=${f%%\?*}; cat "$D/${f##*/}" ;;
  *) exit 1 ;;
esac
GH
  } | gh_script
}

# cleanup <slug> <finished offset> <pr number> <sha> <changed file...>: a merged cleanup item
cleanup() {
  red_item "$1" done "chore(x): $1" $(($2 - 60)) "$2" "o/r#$3" "$4" ok 'cleanup tier3'
  printf '%s\n' "${@:5}" > "$GHD/files.$4"
}

@test "hold: a repo schedules-sync lists on Forgejo with another base is read under that name and base" {
  hold_setup
  echo '[{"forge":"github","repo":"O/other","base":"trunk","host":null,"clone":null},
    {"forge":"forgejo","repo":"O/R","base":"master","host":"git.example.test","clone":null}]' > "$GHD/repos"
  sed -i 's|\[ "$1 $3 $4" = "runs --branch main" \]|[ "$1 $2 $3 $4" = "runs forgejo:o/r --branch master" ]|' "$SS_FIXTURE/ss.script"
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'is not in the run ledger'
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit'
}

@test "hold: a merge an item records as host/owner/repo is read under the ledger's Forgejo name" {
  hold_setup
  echo '[{"forge":"forgejo","repo":"O/R","base":"main","host":"git.example.test","clone":null}]' > "$GHD/repos"
  # the real reader knows a Forgejo repo by forgejo:owner/repo alone and exits 3 on its host form (ar-13619)
  sed -i 's|^\[ "$1 $3 $4" = "runs --branch main" \]|[ "$2" = forgejo:o/r ] \|\| exit 3\n&|' "$SS_FIXTURE/ss.script"
  grep -q '= forgejo:o/r ]' "$SS_FIXTURE/ss.script"
  red_item hit done 'chore(x): hit' -7260 -7200 'git.example.test/o/r#5' aaa11111 ok 'cleanup tier3'
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'is not in the run ledger'
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit'
}

@test "hold: a merge recorded under a moved repo's old slug is held against the main the ledger lists" {
  hold_setup
  echo '[{"forge":"github","repo":"n/r","base":"main","host":null,"clone":null}]' > "$GHD/repos"
  # the ledger reads only the new slug; GitHub answers the old one with it, and its commits are read there
  sed -i 's|^\[ "$1 $3 $4" = "runs --branch main" \]|[ "$2" = n/r ] \|\| exit 3\n&|' "$SS_FIXTURE/ss.script"
  sed -i 's|^case "\$\*" in$|&\n  "api repos/o/r --jq .full_name") echo n/r ;;\n  *repos/n/r/commits/*) s=$*; s=${s##*commits/}; cat "$D/files.${s%%\\?*}" ;;|' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  # both stubs took the patch, so a fixture change fails here and not as a misleading hold line
  grep -q '= n/r ]' "$SS_FIXTURE/ss.script"
  grep -q 'repos/o/r --jq .full_name' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  echo 'lint failed' > "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'is not in the run ledger'
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit'
}

@test "hold: a repo that moved twice is followed through the kept answer of its first move to the main the ledger lists" {
  hold_setup
  echo '[{"forge":"github","repo":"n/r","base":"main","host":null,"clone":null}]' > "$GHD/repos"
  # o/r's first move was kept as m/r (repo_moved); m/r has since moved to n/r, the slug the ledger lists
  mkdir -p "$XDG_CACHE_HOME/repo-moved"; echo m/r > "$XDG_CACHE_HOME/repo-moved/o_r"
  sed -i 's|^\[ "$1 $3 $4" = "runs --branch main" \]|[ "$2" = n/r ] \|\| exit 3\n&|' "$SS_FIXTURE/ss.script"
  sed -i 's|^case "\$\*" in$|&\n  "api repos/m/r --jq .full_name") echo n/r ;;\n  *repos/n/r/commits/*) s=$*; s=${s##*commits/}; cat "$D/files.${s%%\\?*}" ;;|' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  grep -q '= n/r ]' "$SS_FIXTURE/ss.script"
  grep -q 'repos/m/r --jq .full_name' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  echo 'lint failed' > "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'is not in the run ledger'
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit'
}

@test "hold: a prs-only repo is skipped quietly, so hold rows still retire" {
  hold_setup
  echo '[{"forge":"prs-only","repo":"O/R","base":"main","host":null,"clone":null}]' > "$GHD/repos"
  touch "$GHD/unsynced"   # a runs read would exit 3 (not in the ledger): it must not happen
  cleanup kept -3600 5 aaa11111 .local/bin/tool
  board_row ' ' 'fix(hold): liveness-179 went red after cleanup merges kept (pr 5 at aaa11111)'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'is not in the run ledger'
  assert_line 'retire: fix(hold): liveness-179 went red'
}

@test "hold: main going red on a merge's area test names that merge, and only that one" {
  hold_setup
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  cleanup other -7100 6 bbb22222 .local/bin/elsewhere
  cleanup after -1200 7 ccc33333 .local/bin/tool
  cleanup old -100000 8 ddd44444 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201; ci 3 failure bbb22222 -7101; ci 4 failure ccc33333 -1201
  failed 2 integ/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit (PR 5 at aaa11111): shell tests red at aaa11111: tests/integ/tool.bats #high'
}

@test "hold: a bats warning's trace names no failed file, only a TAP diagnostic does (ar-4122)" {
  # NEGATIVE CONTROL: any "in test file" counted, so a BW02 warning put a passing file on the row.
  hold_setup
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  failed 2 integ/tool.bats
  printf 'fast tier\tFast tier\t2026-11-06T17:49:04Z        in test file unit/warned.bats, line 363)\n' >> "$GHD/log.2"
  printf 'fast tier\tFast tier\t2026-11-06T17:49:04Z # (in test file unit/body.bats, line 9)\n' >> "$GHD/log.2"
  printf 'fast tier\tFast tier\t2026-11-06T17:49:04Z # (from function `setup'"'"' in test file unit/setup.bats, line 12)\n' >> "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'shell tests red at aaa11111: tests/integ/tool.bats, tests/unit/body.bats, tests/unit/setup.bats #high'
  refute_output --partial 'warned.bats'
}

@test "hold: a run ledger past the 128 KB argument limit still reads (ar-1619)" {
  # NEGATIVE CONTROL: with runs passed as --argjson, jq failed to exec (Argument list too long) and no row was filed.
  hold_setup
  cleanup hit -7200 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  jq -c --arg at "$(date -u -d "@$((T0 - 90000))" +%FT%TZ)" '. + [range(1500) as $i | {id: (1000 + $i), event: "push",
    name: "shell tests", status: "completed", conclusion: "success", head_sha: "fill\($i)\("0" * 32)", created_at: $at}]' \
    "$GHD/runs" > "$GHD/runs.new" && mv "$GHD/runs.new" "$GHD/runs"
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  failed 2 integ/tool.bats
  [ "$(jq -c 'map(select(.event == "push"))' "$GHD/runs" | wc -c)" -gt 131072 ]
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'Argument list too long'
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red after cleanup merge hit (PR 5 at aaa11111)'
}

@test "hold: a merge whose own run stayed green still counts when its area goes red within the window" {
  hold_setup
  cleanup first -80000 5 aaa11111 .local/bin/tool
  cleanup late -3700 6 bbb22222 .local/bin/other
  echo 'run tool' > "$GHD/tool.bats"
  ci 1 success aaa11111 -80001; ci 2 failure bbb22222 -3600
  failed 2 unit/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'cleanup merge first (PR 5 at aaa11111)'
}

@test "hold: a merge's own run counts under another title, since a workflow is its file (ar-1048)" {
  # NEGATIVE CONTROL: matched by title, its run is not found, so the merge dates from its later close and reads as after the red.
  hold_setup
  cleanup first -1000 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  CI_NAME='shell (old)' ci 1 success aaa11111 -3000
  ci 2 failure bbb22222 -2000
  failed 2 unit/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'cleanup merge first (PR 5 at aaa11111)'
}

@test "hold: a cleanup item with one PR per repo counts the merge in each repo by its own commit" {
  # NEGATIVE CONTROL: the one-ref match dropped an item whose pr: is "o/p#9 o/r#5" from the hold.
  hold_setup
  red_item split done 'chore(x): split' -7260 -7200 'o/p#9 o/r#5' 'eee55555 aaa11111' ok 'cleanup tier3'
  printf '%s\n' .local/bin/tool > "$GHD/files.aaa11111"
  echo 'run tool' > "$GHD/tool.bats"
  ci 1 success zzz00000 -7300; ci 2 failure aaa11111 -7201
  failed 2 integ/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'cleanup merge split (PR 5 at aaa11111)'
}

@test "hold: a changed test file is its own area, and the shared harness is every area" {
  hold_setup
  cleanup own -7200 5 aaa11111 tests/unit/plain.bats
  cleanup harness -7100 6 bbb22222 tests/helpers/sandbox.bash
  echo 'names nothing' > "$GHD/plain.bats"
  ci 1 success zzz00000 -7300; ci 2 failure bbb22222 -7000
  failed 2 unit/plain.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'cleanup merges own (PR 5 at aaa11111), harness (PR 6 at bbb22222): '
}

@test "hold: a red naming no bats file counts only against the merges since the last green" {
  hold_setup
  cleanup before -7200 5 aaa11111 .local/bin/tool
  cleanup inrange -3600 6 bbb22222 .local/bin/other
  ci 1 success aaa11111 -7201; ci 2 failure bbb22222 -3601
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
  assert_output --partial 'hold: cannot read the log of run 2 on o/r'
  : > "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'hold: cannot read the log of run 2 on o/r'
  echo 'lint: a red that is no bats file' > "$GHD/log.2"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output 'fix(hold): ci-bbb22222-shell-tests went red after cleanup merge inrange (PR 6 at bbb22222): shell tests red at bbb22222, no bats file named #high'
}

@test "hold: no row for a main green again, a red already there before the merge, or no green in view" {
  hold_setup
  cleanup a -3600 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  failed 2 unit/tool.bats
  ci 1 success zzz00000 -7200; ci 2 failure aaa11111 -3601; ci 3 success fix00000 -600
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
  printf '[]' > "$GHD/runs"; ci 1 success zzz00000 -9000; ci 2 failure yyy00000 -7200; ci 3 failure aaa11111 -3601
  failed 2 unit/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
  printf '[]' > "$GHD/runs"; ci 2 failure aaa11111 -3601
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
}

@test "hold: a scheduled run going red is no merge's fault, and what cannot change is read once" {
  hold_setup
  cleanup a -3600 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  failed 2 unit/tool.bats
  ci 1 success aaa11111 -3601; CI_EVENT=schedule ci 2 failure bbb22222 -1800
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
  printf '[]' > "$GHD/runs"; ci 1 success zzz00000 -7200; ci 2 failure aaa11111 -3601
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'fix(hold): ci-aaa11111-shell-tests went red'
  rm "$GHD/log.2" "$GHD/tool.bats" "$GHD/files.aaa11111"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'unit/tool.bats'
}

@test "hold: a cancelled merge run still dates the merge, and an unreadable repo is said, not green, and reads reds_unfixed ?" {
  hold_setup
  cleanup a -3590 5 aaa11111 .local/bin/tool
  echo 'run tool' > "$GHD/tool.bats"
  ci 1 success zzz00000 -7200; ci 2 cancelled aaa11111 -3600; ci 3 failure bbb22222 -3595
  failed 3 unit/tool.bats
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'cleanup merge a (PR 5 at aaa11111)'
  run "$SUBJECT" ledger
  assert_line --regexp '^reds_unfixed=[0-9]+$'
  touch "$GHD/down"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'hold: cannot read the runs on o/r main'
  refute_output --partial 'fix(hold)'
  # what is red now is partly unread, so reds_unfixed reads ? and the reds list says what it may miss (ar-5413)
  run "$SUBJECT" ledger
  assert_line 'reds_unfixed=?'
  run "$SUBJECT" reds
  assert_success
  assert_line 'unreadable: a cleanup hold or the agent-runtime board could not be read, so a fix below may read fixed while its red is live'
  # --json keeps stdout pure JSON and exit 0 for the overviews; the line goes to stderr
  bats_require_minimum_version 1.5.0
  run --separate-stderr "$SUBJECT" reds --json
  assert_success
  jq -s . <<<"$output" >/dev/null
  [[ "$output" != *unreadable:* ]]
  [[ "$stderr" == *'unreadable: a cleanup hold or the agent-runtime board could not be read'* ]]
}

# liveness_runner <name> <owner/repo> <command path>: a scheduled runner whose COMMAND is that path
# in a checkout of the repo, run through a stow-style link under $HOME, and a fleet-liveness probe
# line naming it FAILED
liveness_runner() {
  local src="$SANDBOX/src-${2//\//-}"
  [ -d "$src/.git" ] || { git init -q "$src"; git -C "$src" remote add origin "git@github.com:$2.git"; }
  mkdir -p "$(dirname "$src/$3")" "$HOME/.local/bin"; touch "$src/$3"
  ln -sf "$src/$3" "$HOME/.local/bin/$1"
  printf 'NAME=%s\nCOMMAND="$HOME/.local/bin/%s run"\nSCHEDULE=daily\n' "$1" "$1" > "$LEDGER_CONF_DIR/$1.conf"
  printf '%s: FAILED\n' "$1" >> "$TRIAGE_WATCH_STATE/fleet-liveness.out"
}

@test "hold: fleet-liveness going red after cleanup merges is one row naming them, the watch's trip a symptom under it" {
  hold_setup
  liveness_runner tool o/r x
  liveness_runner tool2 O/R y
  cleanup near -7200 5 aaa11111 x
  cleanup near2 -7100 6 bbb22222 y
  cleanup miss -7000 9 eee55555 .local/bin/other
  cleanup after -600 7 ccc33333 z
  cleanup old -100000 8 ddd44444 w
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merges near (PR 5 at aaa11111), near2 (PR 6 at bbb22222): fleet-liveness tripped, evidence: watch-companion-loop list --long fleet-liveness #high"
  assert_line --regexp '^  symptom: check\(watch\): fleet-liveness tripped since '
  assert_equal "${#lines[@]}" 2
}

@test "hold: fleet-liveness names a Forgejo merge an item records as host/owner/repo" {
  hold_setup
  echo '[{"forge":"forgejo","repo":"O/R","base":"main","host":"git.example.test","clone":null}]' > "$GHD/repos"
  liveness_runner tool o/r x
  git -C "$SANDBOX/src-o-r" remote set-url origin https://git.example.test/o/r.git
  red_item near done 'chore(x): near' -7260 -7200 'git.example.test/o/r#5' aaa11111 ok 'cleanup tier3'
  echo x > "$GHD/files.aaa11111"
  sed -i 's#^  \*repos/o/r/commits/\*)#  *repos/git.example.test/o/r/commits/*|*repos/o/r/commits/*)#' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  grep -q 'repos/git.example.test/o/r/commits' "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.script"
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --partial "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merge near (PR 5 at aaa11111)"
}

@test "hold: a fleet-liveness with a row: key is folded into the hold row too" {
  hold_setup
  liveness_runner tool o/r x
  cleanup near -7200 5 aaa11111 x
  watch fleet-liveness TRIP -3600 urgent
  echo 'row: fix(liveness)' >> "$TRIAGE_WATCHES/fleet-liveness.yaml"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --partial "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merge near (PR 5 at aaa11111)"
  assert_line --regexp '^  symptom: fix\(liveness\): .*flipped red'
  assert_equal "${#lines[@]}" 2
}

@test "hold: fleet-liveness names no cleanup merge that cannot reach the tripped runner (ar-1332)" {
  hold_setup
  # trader-research-sync runs from the private repo; six dotfiles cleanups landed before it failed
  liveness_runner trader-research-sync o/p .local/bin/agentctl-trader-research-sync
  printf 'fleet: no machine is known to hold the fleet lease: fleet-lease status\n' >> "$TRIAGE_WATCH_STATE/fleet-liveness.out"
  cleanup ledger-coverage -7200 1627 722523a2 .local/bin/day-log
  cleanup board-orphan -7100 1633 bd2d640e .local/bin/agent-queue
  cleanup merged-open-rows -7000 1619 00f8a763 .local/bin/notes-board
  cleanup ar-1086 -6900 1626 47319a7f .claude/skills/fix-red/SKILL.md
  cleanup ar-1086b -6800 689 00c84ae5 docs/x.md
  cleanup ar-275 -6700 1625 bc7b9807 .local/bin/agentctl-trader-research-sync
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'fix(hold)'
  assert_output --partial 'check(watch): fleet-liveness tripped since'
  # the same path in the runner's own repo is a suspect
  liveness_runner tool o/r .local/bin/agentctl-trader-research-sync
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merge ar-275 (PR 1625 at bc7b9807): fleet-liveness tripped, evidence: watch-companion-loop list --long fleet-liveness #high"
  assert_line --regexp '^  symptom: check\(watch\): fleet-liveness tripped since '
  assert_equal "${#lines[@]}" 2
  cleanup unread -6600 1700 fff66666 .local/bin/agentctl-trader-research-sync
  touch "$GHD/down"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'hold: cannot read the files of o/r fff66666'
}

@test "hold: fleet-liveness names a merge that deleted the runner's script or changed a ~ COMMAND, and an unread probe is unknown" {
  hold_setup
  liveness_runner gone o/r .local/bin/gone
  rm "$SANDBOX/src-o-r/.local/bin/gone"
  liveness_runner tilde o/r .local/bin/tilde
  sed -i 's|\$HOME|~|' "$LEDGER_CONF_DIR/tilde.conf"
  cleanup delete -7200 5 aaa11111 .local/bin/gone
  cleanup edit -7100 6 bbb22222 .local/bin/tilde
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merges delete (PR 5 at aaa11111), edit (PR 6 at bbb22222)"
  rm "$TRIAGE_WATCH_STATE/fleet-liveness.out"
  run "$SUBJECT" reds
  assert_output --partial 'hold: cannot read the fleet-liveness probe output'
}

@test "hold: a fleet-liveness flap is no row, and a trip no merge precedes stays the watch's own" {
  hold_setup
  liveness_runner tool o/r x
  cleanup near -7200 5 aaa11111 x
  watch fleet-liveness TRIP -60 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'fix(hold)'
  watch fleet-liveness TRIP -9000 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'check(watch): fleet-liveness tripped since'
  refute_output --partial 'fix(hold)'
}

@test "hold: a routed hold row queues one red for the red, whatever the merges it names" {
  hold_setup
  printf '^fix\\(hold\\): ([a-z0-9-]+) went red\tagent\t-\trevert or fix it\t#size/s\n' > "$TRIAGE_ROUTES"
  liveness_runner tool o/r x
  cleanup a -7200 5 aaa11111 x
  cleanup b -7100 6 bbb22222 y
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial '; fix: revert or fix it #size/s #high (agent)'
}

@test "reds: a merged cleanup item records its hold, and only a real red counts as unfixed" {
  hold_setup
  liveness_runner tool o/r x
  liveness_runner tool2 o/r w
  cleanup holding -3600 5 aaa11111 x
  cleanup held -95000 6 bbb22222 y
  cleanup gone -200000 7 ccc33333 z
  cleanup broke -7200 8 ddd44444 w
  red_item nomerge done 'chore(x): nomerge' -7200 -3600 - - failed 'cleanup tier3'
  red_item fixit done 'fix(hold): ci-ccc33333-shell-tests went red after cleanup merge gone (PR 7 at ccc33333): x' -190000 -180000 o/r#9 eee55555 ok 'red cause:h1'
  watch fleet-liveness TRIP -3600 urgent
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.outcome) \(.fix_min) \(.cleanup)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'fixit fixed 166 null' 'holding went red null true' 'held held null true' 'gone recovered null true' 'broke went red null true')"
  run "$SUBJECT" reds
  assert_line '1 red fix in 7d: 1 fixed'
  assert_line '4 cleanup merges in 7d: 1 held, 1 recovered, 2 went red'
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 0
  rm "$TRIAGE_WATCH_STATE/fleet-liveness.state"
  run "$SUBJECT" reds
  assert_line '4 cleanup merges in 7d: 1 held, 2 holding, 1 recovered'
}

@test "reds: a hold red that is red now counts as its own red, by the row it filed" {
  hold_setup
  liveness_runner tool o/r x
  cleanup a -7200 5 aaa11111 x
  watch fleet-liveness TRIP -3600 urgent
  red_item fixit done "fix(hold): liveness-$((T0 - 3600)) went red after cleanup merge a (PR 5 at aaa11111): x" -3000 -600 o/r#9 eee55555 ok 'red cause:h1'
  run "$SUBJECT" reds --json
  run jq -rs 'map("\(.slug) \(.red) \(.outcome)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' "fixit hold liveness-$((T0 - 3600)) still red" 'a cleanup chore(x): a went red')"
}

@test "hold: a ci red files one row, and once its fix landed no pass files or reopens one, and an open twin closes (ar-8889)" {
  # NEGATIVE CONTROL: the red stays in hold_reds until main's next run of its workflow, so every pass
  # after the fix landed reopened or filed its row again: eight rows for ci-b943549e-fleet-agent-image.
  hold_setup
  cleanup a -7200 5 b943549e .local/bin/tool
  CI_NAME='fleet-agent image' ci 1 success zzz00000 -7300
  CI_NAME='fleet-agent image' ci 2 failure b943549e -7000
  echo 'denied: installation not allowed to write' > "$GHD/log.2"
  key='fix(hold): ci-b943549e-fleet-agent-image went red'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -cF -- "--owner agent add $key after cleanup merge a (PR 5 at b943549e)" "$NLOG"
  assert_output 1
  run grep -cF -- "$key" "$BOARD"
  assert_output 1
  # the fix lands: its item is done with a PR, and agent-land closes its row
  id=$(grep -F -- "$key" "$BOARD" | grep -o 'id:[a-z]*-[0-9]*' | cut -d: -f2)
  [ -n "$id" ]
  grep -vF -- "$key" "$BOARD" > "$BOARD.new" && mv "$BOARD.new" "$BOARD"
  red_item "$id" done "$key after cleanup merge a (PR 5 at" -3000 -600 o/r#9 eee55555 ok "red cause:x"
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial "triage: $key has a landed fix: no row"
  run grep -cF -- "--owner agent add $key" "$NLOG"
  assert_output 0
  # and with the closed row in the board feed, a pass does not reopen it either
  closed_feed "personal agent-runtime $id 2026-12-09 $key after cleanup merge a (PR 5 at b943549e): x"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -cF -- "$key" "$NLOG"
  assert_output 0
  run grep -cF -- "$key" "$BOARD"
  assert_output 0
  # a twin a pass filed before the fix landed is closed, not kept
  board_row ' ' "$key after cleanup merge a (PR 5 at b943549e): x"
  id=$(grep -F -- "$key" "$BOARD" | grep -o 'id:[a-z]*-[0-9]*' | cut -d: -f2)
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -cF -- "--owner agent done $id " "$NLOG"
  assert_output 1
  run grep -cF -- "$key" "$BOARD"
  assert_output 0
}
