#!/usr/bin/env bats
# project-stage-check, --file and the shipped stages.md: the rollup row, its gaps and the stage rows it ships.
# One of the tests/integ/project_stage_check/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 61 (estimated by test share of the old project_stage_check.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# -- --file: a stage's failing rows on one rollup row under the open epic for its target --

epics() { jq -n --argjson e "$1" '[{name: "shooter", epics: $e}]' > "$NOTES_FIXTURE/stats.json"; }

board_row() { board "$1"; parses "$1"; }

# parses <row> [title] [area]: `notes row parse` answers it, and its form `board` writes (`own`), as chore(<area>): <title>,
# by default chore(beta): A changelog (a lookup table, never the grammar: that lives in notes-cli alone)
parses() {
  local l
  for l in "$1" "$(own "$1")"; do printf '%s\tchore\t%s\t%s\t1\n' "$l" "${3:-beta}" "${2:-A changelog}" >> "$NOTES_FIXTURE/row.parse"; done
}

# license_row: a second beta row that fails until LICENSE exists.
license_row() { sed -i 's/^| beta | base | A changelog .*/&\n| beta | base | A license | `[ -f LICENSE ]` | engineering |/' "$STAGES_DOC"; }

# rollup <id> <stage> <prio> <line>...: an open rollup row of <stage> with these list lines.
rollup() {
  local id="$1" s="$2" p="$3"; shift 3
  printf -- '- [ ] chore(stage): meet the %s stage standard #of/sh-1 #size/m #%s <!-- id:%s -->\n' "$s" "$p" "$id"
  printf '  from project-stage-check shooter --file: the stages.md rows this project fails for #%s, one a line; a met row leaves the list and the row closes when none is left\n' "$s"
  printf '  goal: meet the %s stage standard\n' "$s"
  printf '  check: every failing row of #%s is listed, held or closed by its own row\n' "$s"
  [ $# -eq 0 ] || printf '  %s\n' "$@"
}

# ptask_calls: the `notes ptask` calls the run made, each with its multi-line arguments.
ptask_calls() { awk '/^notes /{ p = /^notes ptask/ } p' "$NOTES_FIXTURE/calls.log"; }

HEAD_BETA='from project-stage-check shooter --file: the stages.md rows this project fails for #beta, one a line; a met row leaves the list and the row closes when none is left'

GB='goal: meet the beta stage standard'

CB='check: every failing row of #beta is listed, held or closed by its own row'

CL='#beta: A changelog, check: `[ -f CHANGELOG.md ]`'

LI='#beta: A license, check: `[ -f LICENSE ]`'

# wrap_notes <case pattern> <exit> [stderr]: a notes on PATH that prints [stderr] and exits <exit>
# when its arguments match, else runs the stub.
wrap_notes() {
  mkdir -p "$HOME/bin"
  printf '#!/usr/bin/env bash\ncase "$*" in %s) printf "notes %%s\\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf %%s %q >&2; exit %s ;; esac\nexec %q "$@"\n' \
    "$1" "${3:-}" "$2" "$(command -v notes)" > "$HOME/bin/notes"
  chmod +x "$HOME/bin/notes"
}

# -- predicates in the real stages.md, run against fixtures --

# real_check <requirement prefix>: the Check cell of that row in the shipped stages.md, as the
# only Requirements row of the test's doc.
real_row() {
  local row
  row="$(grep -F "| $1" "$REPO_ROOT/.local/src/docs/stages.md" | awk 'NR<=1')"
  [ -n "$row" ] || { echo "no row: $1" >&2; return 1; }
  { printf '# Stages\n\n## Requirements\n\n| Stage | Applies | Requirement | Check | Dept |\n|---|---|---|---|---|\n%s\n\n' "$row"; real_depts; } > "$STAGES_DOC"
}

# real_depts: the Departments section of the shipped stages.md, which every Dept cell must name.
real_depts() {
  awk '/^## /{p = ($0 == "## Departments")} p' "$REPO_ROOT/.local/src/docs/stages.md"
}

# rs_stub <stages-json>: release-state's snapshot as the stage rows read it.
rs_stub() {
  printf '{"rows": [], "stages": %s}\n' "$1" > "$SANDBOX/rs.json"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/rs.json" > "$SANDBOX/bin/release-state"
  chmod +x "$SANDBOX/bin/release-state"
}

@test "file: every failing row of the stage goes on one rollup row under the stage epic" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter, testers"}]'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^row +sh-7 +meet the beta stage standard, filed$'
  assert_line --regexp '^filed +beta +A changelog$'
  assert_line --regexp '^filed +beta +A license$'
  assert_line 'file: shooter #beta: 2 failing, 2 listed on sh-7 (2 new), 0 held by their own row, 0 closed or dropped, 0 met and closed'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent add chore(stage): meet the beta stage standard #of/sh-1 #size/m --detail $HEAD_BETA --detail $GB --detail $CB --detail $CL --detail $LI --origin project-stage-check"
  # Untagged, the triager judges it; from the Enforced from date the gate blocks on its gaps, so the rollup is #high.
  : > "$NOTES_FIXTURE/calls.log"
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --file
  assert_called 'meet the beta stage standard #of/sh-1 #size/m #high --why blocks-work --detail'
  # NEGATIVE CONTROL: an add that prints no id is an error, and nothing is folded into nothing.
  : > "$NOTES_FIXTURE/calls.log"; : > "$NOTES_FIXTURE/ptask.agent.added"
  run "$CHECK" shooter --file
  assert_failure 1
  assert_line --regexp '^error +rollup +meet the beta stage standard \(ptask add exit 0, no id\)$'
  assert_not_called 'drop'
  # A sheet notes cannot parse fails the run rather than filing a twin of every row on it.
  board_row '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  mkdir -p "$HOME/bin"; printf '#!/usr/bin/env bash\n[ "$1" != row ] || exit 1\n' > "$HOME/bin/notes"; chmod +x "$HOME/bin/notes"
  : > "$NOTES_FIXTURE/calls.log"
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_failure 2
  assert_output --partial 'notes row parse failed'
  assert_not_called 'ptask'
}

@test "file: a rerun with the list as the check reads it writes nothing" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 beta low "$CL" "$LI")"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +beta +A changelog$'
  assert_line --regexp '^open +beta +A license$'
  assert_line 'file: shooter #beta: 2 failing, 2 listed on sh-7 (0 new), 0 held by their own row, 0 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
  # Trailing blanks the sheet keeps are no change either.
  sed -i '/^  /s/$/  /' "$LAB/README.md"
  run "$CHECK" shooter --file
  assert_output --partial '2 listed on sh-7 (0 new)'
  assert_not_called 'ptask'
}

@test "file: a row that passes now leaves the list, and a row that starts failing joins it" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 beta low "$CL" "$LI")"
  touch "$REPO/Assets/Games/Shooter/LICENSE"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^met +sh-7 +A license$'
  assert_line --regexp '^open +beta +A changelog$'
  assert_line 'file: shooter #beta: 1 failing, 1 listed on sh-7 (0 new), 0 held by their own row, 0 closed or dropped, 1 met and closed'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent edit sh-7 --brief $HEAD_BETA
$GB
$CB
$CL"
  rm "$REPO/Assets/Games/Shooter/LICENSE"; board "$(rollup sh-7 beta low "$CL")"; : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^filed +beta +A license$'
  assert_output --partial '2 listed on sh-7 (1 new)'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent edit sh-7 --brief $HEAD_BETA
$GB
$CB
$CL
$LI"
}

@test "file: the rollup closes, with the check as proof, once no row is left to list" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 beta low "$CL")"
  printf '# log\n' > "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^row +sh-7 +meet the beta stage standard, closed: no gap left to list$'
  assert_line --regexp '^met +sh-7 +A changelog$'
  assert_line 'file: shooter #beta: 0 failing, 0 listed, sh-7 closed, 0 held by their own row, 0 closed or dropped, 1 met and closed'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent done sh-7 --proof check:project-stage-check shooter PASS $(date +%F)"
  # NEGATIVE CONTROL: with no rollup open and nothing failing, nothing is written.
  board ''; : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_line 'file: shooter #beta: 0 failing, 0 listed, 0 held by their own row, 0 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
}

@test "file: the rows this check filed for each gap fold into the rollup, a reworded one by its from line" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(printf -- '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->\n%s\n- [ ] docs(docs): add a license file #low <!-- id:sh-3 -->\n%s' \
    "$(from '[ -f CHANGELOG.md ]')" "$(from '[ -f LICENSE ]')")"
  parses '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  parses '- [ ] docs(docs): add a license file #low <!-- id:sh-3 -->' 'add a license file' docs
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^folded +sh-2 +A changelog \(into sh-7\)$'
  assert_line --regexp '^folded +sh-3 +A license \(into sh-7\)$'
  assert_line 'file: shooter #beta: 2 failing, 2 listed on sh-7 (2 new), 0 held by their own row, 0 closed or dropped, 0 met and closed, 2 folded'
  assert_called 'notes ptask shooter --owner agent drop sh-2 --dup sh-7'
  assert_called 'notes ptask shooter --owner agent drop sh-3 --dup sh-7'
  # NEGATIVE CONTROL: a row folded into the rollup is no closed twin, so the next run keeps
  # its gap listed and writes nothing.
  board "$(rollup sh-7 beta low "$CL" "$LI"; printf -- '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 dup:sh-7 -->\n%s' "$(from '[ -f CHANGELOG.md ]')")"
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 dup:sh-7 -->'
  : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_output --partial '2 failing, 2 listed on sh-7 (0 new), 0 held by their own row, 0 closed or dropped'
  assert_not_called 'ptask'
}

@test "file: a twin closed as dup of an open twin leaves the gap open, and the open one folds" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(printf -- '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->\n%s' "$(from '[ -f CHANGELOG.md ]')")"
  parses '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  mkdir -p "$LAB/agent/versions"
  printf -- '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-2 -->\n%s\n' "$(from '[ -f CHANGELOG.md ]')" > "$LAB/agent/versions/v0.0.1.md"
  parses '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-2 -->' 'add a CHANGELOG' docs
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^filed +beta +A changelog$'
  assert_line --regexp '^folded +sh-2 +A changelog \(into sh-7\)$'
  assert_line 'file: shooter #beta: 1 failing, 1 listed on sh-7 (1 new), 0 held by their own row, 0 closed or dropped, 0 met and closed, 1 folded'
  # The next run follows the chain: sh-3 into sh-2, sh-2 into the rollup; nothing is written.
  board "$(rollup sh-7 beta low "$CL"; printf -- '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 dup:sh-7 -->\n%s' "$(from '[ -f CHANGELOG.md ]')")"
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 dup:sh-7 -->'
  : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_output --partial '1 failing, 1 listed on sh-7 (0 new), 0 held by their own row, 0 closed or dropped'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: a twin closed as dup of a row that is no twin hands the gap to that row: closed.
  board '- [ ] feat(docs): release notes <!-- id:sh-9 -->'; parses '- [ ] feat(docs): release notes <!-- id:sh-9 -->' 'release notes' docs
  printf -- '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-9 -->\n%s\n' "$(from '[ -f CHANGELOG.md ]')" > "$LAB/agent/versions/v0.0.1.md"
  parses '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-9 -->' 'add a CHANGELOG' docs
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^closed +beta +A changelog$'
  assert_not_called 'ptask'
  # A dup cycle, and a row that is its own dup, hold nothing: the gap stays closed.
  printf -- '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-4 -->\n%s\n- [x] chore(beta): A changelog #size/s <!-- id:sh-4 dup:sh-3 -->\n%s\n- [x] chore(beta): A changelog #size/s <!-- id:sh-5 dup:sh-5 -->\n%s\n' \
    "$(from '[ -f CHANGELOG.md ]')" "$(from '[ -f CHANGELOG.md ]')" "$(from '[ -f CHANGELOG.md ]')" > "$LAB/agent/versions/v0.0.1.md"
  parses '- [x] docs(docs): add a CHANGELOG #size/s <!-- id:sh-3 dup:sh-4 -->' 'add a CHANGELOG' docs
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-4 dup:sh-3 -->'
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-5 dup:sh-5 -->'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^closed +beta +A changelog$'
  assert_not_called 'ptask'
}

@test "file: a gap held by a row in progress, a parent, a human row or a row with no from line stays off the list, untouched" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(printf -- '- [/] chore(beta): A changelog <!-- id:sh-2 -->\n%s\n- [ ] chore(beta): A license <!-- id:sh-3 -->\n%s\n  - [ ] fix(x): a child <!-- id:sh-4 -->' \
    "$(from '[ -f CHANGELOG.md ]')" "$(from '[ -f LICENSE ]')")"
  parses '- [/] chore(beta): A changelog <!-- id:sh-2 -->'
  parses '- [ ] chore(beta): A license <!-- id:sh-3 -->' 'A license'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +beta +A changelog \(held by sh-2\)$'
  assert_line --regexp '^open +beta +A license \(held by sh-3\)$'
  assert_line 'file: shooter #beta: 2 failing, 0 listed, 2 held by their own row, 0 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
  # A human-sheet row, and an agent row with no from line (a hand-written twin), hold their gap too.
  printf -- '- [ ] chore(beta): A changelog <!-- id:sh-5 -->\n' >> "$LAB/README.md"
  parses '- [ ] chore(beta): A changelog <!-- id:sh-5 -->'
  board '- [ ] chore(beta): A license <!-- id:sh-6 -->'; parses '- [ ] chore(beta): A license <!-- id:sh-6 -->' 'A license'
  run "$CHECK" shooter --file
  assert_line --regexp '^open +beta +A changelog \(held by sh-5\)$'
  assert_line --regexp '^open +beta +A license \(held by sh-6\)$'
  assert_not_called 'ptask'
  # An open rollup whose every gap is held closes, saying so in its proof, and leaves the holders be.
  board "$(rollup sh-7 beta low "$CL" "$LI"; printf -- '- [ ] chore(beta): A license <!-- id:sh-6 -->')"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^gone +sh-7 +A license$'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent done sh-7 --proof check:project-stage-check shooter --file, each gap left is held or closed by its own row, $(date +%F)"
}

@test "file: a gap the human dropped or closed is never listed again, and a rollup closed by hand is not filed again" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board_row '- [x] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 dropped: not this year -->'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^closed +beta +A changelog$'
  assert_line 'file: shooter #beta: 1 failing, 0 listed, 0 held by their own row, 1 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
  # A row archived into a version note counts as well.
  board ''; mkdir -p "$LAB/agent/versions"
  printf '## Done rows\n- [x] chore(beta): A changelog #size/s <!-- id:sh-2 done:2026-10-01 pr:9 -->\n' > "$LAB/agent/versions/v0.0.9.md"
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 done:2026-10-01 pr:9 -->'
  run "$CHECK" shooter --file
  assert_line --regexp '^closed +beta +A changelog$'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: a row this check closed on a PASS is no closed twin: a regression is listed.
  printf '## Done rows\n- [x] chore(beta): A changelog #size/s <!-- id:sh-2 done:2026-10-01 check:project-stage-check shooter PASS 2026-10-01 -->\n' > "$LAB/agent/versions/v0.0.9.md"
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-2 done:2026-10-01 check:project-stage-check shooter PASS 2026-10-01 -->'
  run "$CHECK" shooter --file
  assert_line --regexp '^filed +beta +A changelog$'
  assert_called 'agent add chore(stage): meet the beta stage standard'
  # A rollup the human closed stays closed for its stage, with the way back named.
  rm -r "$LAB/agent/versions"; : > "$NOTES_FIXTURE/calls.log"
  board "$(rollup sh-7 beta low "$CL" | sed '1s/^- \[ \]/- [x]/; 1s/-->$/dropped: not now -->/')"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^closed +sh-7 +meet the beta stage standard was closed by hand, so it is not filed again \(notes ptask shooter reopen sh-7\)$'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: one this check closed on its own proof is filed again when a gap returns.
  board "$(rollup sh-7 beta low "$CL" | sed "1s/^- \[ \]/- [x]/; 1s/-->\$/done:2026-10-01 check:project-stage-check shooter PASS 2026-10-01 -->/")"
  run "$CHECK" shooter --file
  assert_success
  assert_called 'agent add chore(stage): meet the beta stage standard'
}

@test "file: with no open epic the stage's epic is filed on the human sheet once, and the rollup goes under it" {
  epics '[]'
  printf -- '- [ ] epic(stage): beta to standard <!-- id:sh-9 -->\n' > "$NOTES_FIXTURE/ptask.added"
  run "$CHECK" shooter --stage beta --file
  assert_success
  assert_line --regexp '^filed +beta +A changelog$'
  assert_output --partial 'epic    beta        beta to standard (sh-9)'
  assert_line 'file: shooter #beta: 1 failing, 1 listed on sh-7 (1 new), 0 held by their own row, 0 closed or dropped, 0 met and closed, 1 epic opened'
  assert_called 'notes ptask shooter add epic(stage): beta to standard'
  assert_called 'notes ptask shooter --owner agent add chore(stage): meet the beta stage standard #of/sh-9 #size/m --detail'
  # An epic for another stage is not this target's epic: beta's is still opened.
  : > "$NOTES_FIXTURE/calls.log"
  epics '[{"id":"sh-1","system":"stage","title":"prod for shooter"}]'
  run "$CHECK" shooter --stage beta --file
  assert_called 'notes ptask shooter add epic(stage): beta to standard'
  # NEGATIVE CONTROL: an add that prints no id files no orphan rollup.
  : > "$NOTES_FIXTURE/calls.log"; : > "$NOTES_FIXTURE/ptask.added"; epics '[]'
  run "$CHECK" shooter --stage beta --file
  assert_failure 1
  assert_line --regexp '^error +rollup +meet the beta stage standard \(could not file the stage epic\)$'
  assert_not_called 'ptask shooter --owner agent add'
}

@test "file: with no --stage the target is the stage after the declared one, or a later open epic's" {
  declare_stage alpha
  epics '[]'
  printf -- '- [ ] epic(stage): beta to standard <!-- id:sh-9 -->\n' > "$NOTES_FIXTURE/ptask.added"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^filed +beta +A changelog$'
  assert_called 'notes ptask shooter add epic(stage): beta to standard'
  # A project at the top of the ladder checks its own stage.
  declare_stage prod; : > "$NOTES_FIXTURE/calls.log"
  printf -- '- [ ] epic(stage): prod to standard <!-- id:sh-10 -->\n' > "$NOTES_FIXTURE/ptask.added"
  run "$CHECK" shooter --file
  assert_line --regexp '^filed +beta +A changelog$'
  assert_called 'notes ptask shooter add epic(stage): prod to standard'
  assert_called 'agent add chore(stage): meet the prod stage standard #of/sh-10'
  # A leftover epic for a stage already passed never holds the target below the next one.
  declare_stage alpha; : > "$NOTES_FIXTURE/calls.log"
  epics '[{"id":"sh-1","system":"stage","title":"dev to standard"}]'
  printf -- '- [ ] epic(stage): beta to standard <!-- id:sh-9 -->\n' > "$NOTES_FIXTURE/ptask.added"
  run "$CHECK" shooter --file
  assert_line --regexp '^filed +beta +A changelog$'
  assert_called 'notes ptask shooter add epic(stage): beta to standard'
}

@test "file: when the target rises the rollup is retitled, a second one folds in, and its priority follows the gate" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 alpha low "$CL"; rollup sh-8 dev low '#dev: An old line, check: `false`')"
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^row +sh-7 +meet the beta stage standard, retitled from #alpha$'
  assert_line --regexp '^folded +sh-8 +another stage rollup \(into sh-7\)$'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent edit sh-7 --text chore(stage): meet the beta stage standard #of/sh-1
notes ptask shooter --owner agent edit sh-7 --brief $HEAD_BETA
$GB
$CB
$CL
notes ptask shooter --owner agent tag sh-7 --why blocks-work --remove low
notes ptask shooter --owner agent drop sh-8 --dup sh-7"
  # NEGATIVE CONTROL: a priority set by hand stays, and a rollup in progress is never folded.
  board "$(rollup sh-7 beta urgent "$CL"; rollup sh-8 dev low | sed '1s/^- \[ \]/- [\/]/')"
  : > "$NOTES_FIXTURE/calls.log"
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +sh-8 +another stage rollup, in progress, left as it is$'
  assert_not_called 'ptask'
}

@test "file: a gate that does not block leaves the rollup's priority to the triager, save the #high a retitle clears" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  # A blocking gate raises a #normal the triager judged, as it does a #low.
  board "$(rollup sh-7 beta normal "$CL")"
  STAGE_GATE_TODAY=2026-11-19 run "$CHECK" shooter --file
  assert_success
  assert_called 'notes ptask shooter --owner agent tag sh-7 --why blocks-work --remove normal'
  # Before the Enforced from date a retitle clears the #high the lower stage's gate set.
  board "$(rollup sh-7 alpha high "$CL")"
  : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^row +sh-7 +meet the beta stage standard, retitled from #alpha$'
  assert_called 'notes ptask shooter --owner agent tag sh-7 --remove high'
  assert_not_called 'tag sh-7 --why'
  # NEGATIVE CONTROL: with no retitle, a tag the triager set stays, #high and #low alike.
  for p in high low; do
    board "$(rollup sh-7 beta "$p" "$CL")"
    : > "$NOTES_FIXTURE/calls.log"
    run "$CHECK" shooter --file
    assert_success
    assert_not_called 'ptask shooter --owner agent tag'
  done
}

@test "file: an open agent row whose check now passes is closed by its id with the check as proof" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  printf '# log\n' > "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  board_row '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^met +sh-2 +A changelog$'
  assert_output --partial '0 failing, 0 listed, 0 held by their own row, 0 closed or dropped, 1 met and closed'
  assert_called "notes ptask shooter --owner agent done sh-2 --proof check:project-stage-check shooter PASS $(date +%F)"
  # --json counts the row it closed as closed.
  run --separate-stderr "$CHECK" shooter --file --json
  assert_success
  run jq -c '[.fail, .filed_open, .filed_closed]' <<<"$output"
  assert_output '[0,0,1]'
  # NEGATIVE CONTROL: a human-sheet row and a closed row with the same title are never touched.
  : > "$NOTES_FIXTURE/calls.log"
  printf '# shooter\nVersion: v0.1.0 #dev\n\n## Tasks\n- [ ] chore(beta): A changelog <!-- id:sh-3 -->\n- [x] chore(beta): A changelog <!-- id:sh-4 -->\n' > "$LAB/README.md"
  parses '- [ ] chore(beta): A changelog <!-- id:sh-3 -->'
  parses '- [x] chore(beta): A changelog <!-- id:sh-4 -->'
  run "$CHECK" shooter --file
  assert_success
  assert_not_called 'done'
}

# sheet <rows>: the project's sheet with these rows as written, each owned by its own `#owner/` tag (else the human's).
sheet() { printf '# shooter\nVersion: v0.1.0 #dev\n\n## Tasks\n%s\n' "$1" > "$LAB/README.md"; }

@test "file: an #owner/agent rollup is the agent's, its list read in place, so a rerun writes nothing (ar-8201)" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  sheet "$(rollup sh-7 beta low "$CL" "$LI" | sed '1s/ <!--/ #owner\/agent <!--/')"
  run "$CHECK" shooter --file
  assert_success
  assert_line 'file: shooter #beta: 2 failing, 2 listed on sh-7 (0 new), 0 held by their own row, 0 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: the same rollup untagged is the human's, so the agent files its own.
  sheet "$(rollup sh-7 beta low "$CL" "$LI")"
  run "$CHECK" shooter --file
  assert_called 'notes ptask shooter --owner agent add chore(stage): meet the beta stage standard'
}

@test "file: a passing #owner/agent twin closes by its id, and the human's twin stays (ar-8201)" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  printf '# log\n' > "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  sheet $'- [ ] chore(beta): A changelog #of/sh-1 #size/s #owner/agent <!-- id:sh-2 -->\n- [ ] chore(beta): A changelog #owner/human <!-- id:sh-3 -->'
  parses '- [ ] chore(beta): A changelog #of/sh-1 #size/s #owner/agent <!-- id:sh-2 -->'
  parses '- [ ] chore(beta): A changelog #owner/human <!-- id:sh-3 -->'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^met +sh-2 +A changelog$'
  assert_called "notes ptask shooter --owner agent done sh-2 --proof check:project-stage-check shooter PASS $(date +%F)"
  # NEGATIVE CONTROL: the human-owned twin is never closed.
  assert_not_called 'done sh-3'
}

@test "file: --json reads a board past the kernel's 128 KB argument limit, not a quiet error" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board_row '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  awk 'BEGIN { pad = sprintf("%600s", ""); gsub(/ /, "x", pad); for (i = 0; i < 300; i++) print "- [ ] feat(ui): filler " i " " pad " <!-- id:sh-" (i + 10) " -->" }' >> "$LAB/README.md"
  [ "$(wc -c < "$LAB/README.md")" -gt 140000 ]
  run --separate-stderr "$CHECK" shooter --file --json
  assert_success
  run jq -c '[.fail, .filed_open, .filed_closed]' <<<"$output"
  assert_output '[1,1,0]'
}

@test "file: a title that passes on one row and fails on another stays a gap" {
  sed -i 's/^| beta | base | A changelog .*/&\n| beta | game | A changelog | `false` | engineering |/' "$STAGES_DOC"
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  printf '# log\n' > "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  board_row '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  run "$CHECK" shooter --file
  assert_line --regexp '^open +beta +A changelog \(held by sh-2\)$'
  assert_not_called 'done'
}

@test "file: a priority the open sprint holds is kept and is no failure; any other tag failure is" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 beta low "$CL")"
  wrap_notes '*"--owner agent tag sh-7"*' 1 "refused: changing the priority of 'x', a row of the open v0.1.0 sprint: the cut carries open rows, and only the human moves it"
  STAGE_GATE_TODAY=2026-11-19 PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^held +sh-7 +meet the beta stage standard, #low kept: the open sprint holds it$'
  # NEGATIVE CONTROL: a tag that fails for another reason still counts.
  : > "$NOTES_FIXTURE/calls.log"
  wrap_notes '*"--owner agent tag sh-7"*' 1 'no open task matches'
  STAGE_GATE_TODAY=2026-11-19 PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_failure 1
  assert_line --regexp '^error +sh-7 +meet the beta stage standard \(ptask tag failed\)$'
}

@test "file: a write that fails folds nothing, and a twin from a concurrent run is no failure" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board "$(rollup sh-7 beta low "$CL"; printf -- '- [ ] chore(beta): A license <!-- id:sh-3 -->\n%s' "$(from '[ -f LICENSE ]')")"
  parses '- [ ] chore(beta): A license <!-- id:sh-3 -->' 'A license'
  wrap_notes '*"--owner agent edit sh-7 --brief"*' 1
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_failure 1
  assert_line --regexp '^error +sh-7 +meet the beta stage standard \(ptask edit --brief failed\)$'
  assert_output --partial 'the list on sh-7 not written'
  assert_not_called 'drop'
  # A retitle that fails leaves the list as it was, for the next run to retry both.
  board "$(rollup sh-7 alpha low "$CL")"; : > "$NOTES_FIXTURE/calls.log"
  wrap_notes '*"--owner agent edit sh-7 --text"*' 1
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_failure 1
  assert_line --regexp '^error +sh-7 +meet the beta stage standard \(ptask edit --text failed\)$'
  assert_not_called 'edit sh-7 --brief'
  # Exit 3 from add is its twin check: another run filed the rollup, so this one holds off.
  board ''; : > "$NOTES_FIXTURE/calls.log"
  wrap_notes '*"--owner agent add chore(stage)"*' 3
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +rollup +meet the beta stage standard, filed by another run$'
  refute_output --partial 'failed'
}

@test "file: the rollup files and rewrites through a notes that refuses an unbriefed brief (ar-10002)" {
  license_row
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  # notes refuses an add or an edit --brief that leaves the agent row with no goal: and check: line (ar-9989).
  mkdir -p "$HOME/bin"
  printf '#!/usr/bin/env bash\ncase "$*" in *"--owner agent add chore(stage)"*|*"--owner agent edit sh-7 --brief"*) case "$*" in *goal:*check:*) ;; *) printf "notes %%s\\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "the new brief leaves sh-7 unbriefed" >&2; exit 1 ;; esac ;; esac\nexec %q "$@"\n' \
    "$(command -v notes)" > "$HOME/bin/notes"
  chmod +x "$HOME/bin/notes"
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^row +sh-7 +meet the beta stage standard, filed$'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent add chore(stage): meet the beta stage standard #of/sh-1 #size/m --detail $HEAD_BETA --detail $GB --detail $CB --detail $CL --detail $LI --origin project-stage-check"
  # A rollup filed before ar-10002, with no goal: or check: line, takes the nightly rewrite.
  board "$(rollup sh-7 beta low "$CL" | grep -v '^  goal:\|^  check:')"; : > "$NOTES_FIXTURE/calls.log"
  PATH="$HOME/bin:$PATH" run "$CHECK" shooter --file
  assert_success
  assert_output --partial '2 listed on sh-7 (1 new)'
  run ptask_calls
  assert_output "notes ptask shooter --owner agent edit sh-7 --brief $HEAD_BETA
$GB
$CB
$CL
$LI"
}

@test "file: a rollup in progress is not closed, and a row with no id is held, never dropped" {
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  printf '# log\n' > "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  board "$(rollup sh-7 beta low "$CL" | sed '1s/^- \[ \]/- [\/]/')"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +sh-7 +meet the beta stage standard, no gap left but in progress, left as it is$'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: a row with a from line but no id cannot be dropped by id, so it holds its gap.
  rm "$REPO/Assets/Games/Shooter/CHANGELOG.md"
  board "$(printf -- '- [ ] chore(beta): A changelog\n%s' "$(from '[ -f CHANGELOG.md ]')")"
  parses '- [ ] chore(beta): A changelog'
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^open +beta +A changelog \(held by a row with no id\)$'
  assert_not_called 'ptask'
}

@test "file: a check with a backslash is listed as stages.md spells it" {
  sed -i 's/^| beta | base | A changelog .*/| beta | base | A changelog | `grep -q "a\\.b" CHANGELOG.md` | engineering |/' "$STAGES_DOC"
  grep -qF 'grep -q "a\.b" CHANGELOG.md' "$STAGES_DOC"
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  run "$CHECK" shooter --file
  assert_success
  assert_called '--detail #beta: A changelog, check: `grep -q "a\.b" CHANGELOG.md`'
  assert_not_called 'a\\.b'
}

@test "file: systems rows go under their system's epic, and a long title is cut with the whole text kept" {
  write_systems_doc
  printf '| docs | base | A contributor guide that says how to build, run and test every part of the project from a fresh clone | `false` | onboarding |\n' >> "$SYSTEMS_DOC"
  epics '[{"id":"sh-5","system":"docs","title":"docs for shooter"}]'
  run "$CHECK" shooter --systems --file
  assert_success
  assert_line --regexp '^filed +docs +An architecture doc$'
  assert_line 'file: shooter systems: 2 failing, 2 filed, 0 already open, 0 closed or dropped, 0 met and closed'
  assert_called 'notes ptask shooter --owner agent add chore(docs): An architecture doc #of/sh-5 #size/s --detail'
  assert_called 'add chore(docs): A contributor guide that says how to build, run and test every part of the #of/sh-5 #size/s --detail A contributor guide that says how to build, run and test every part of the project from a fresh clone --detail'
}

@test "file: a systems row marked not applicable is not filed, and its open agent row closes with N/A as proof" {
  write_systems_doc
  jq '.trackers.shooter.not_applicable = [{"system":"docs","criterion":"An architecture doc","why":"w","until":"u"}]' "$PROJECT_MAP_FILE" > "$HOME/map.tmp" && mv "$HOME/map.tmp" "$PROJECT_MAP_FILE"
  local row='- [ ] chore(docs): An architecture doc #size/s <!-- id:sh-2 -->'
  board "$row"
  parses "$row" 'An architecture doc' docs
  run "$CHECK" shooter --systems --file
  assert_success
  assert_line --regexp '^met +sh-2 +An architecture doc$'
  assert_called "notes ptask shooter --owner agent done sh-2 --proof check:project-stage-check shooter --systems N/A $(date +%F)"
  assert_not_called 'add chore(docs): An architecture doc'
}

@test "file: a systems row with no open epic is filed bare, for notes ptask add to link its standing epic" {
  write_systems_doc
  run "$CHECK" shooter --systems --file
  assert_success
  assert_called 'notes ptask shooter --owner agent add chore(docs): An architecture doc #size/s --detail'
  # NEGATIVE CONTROL: systems mode never opens a stage epic on the human sheet.
  assert_not_called 'add epic(stage)'
  refute_output --partial 'epic opened'
}

@test "file: a reworded row dropped before its Check cell changed still holds its gap, by its was: line" {
  write_systems_doc
  epics '[{"id":"sh-5","system":"docs","title":"docs for shooter"}]'
  local row='- [x] chore(docs): write the design notes #of/sh-5 #size/s <!-- id:sh-2 dropped: not this year -->'
  local fr='  from project-stage-check shooter --file, systems.md docs, check: `[ -f ARCHITECTURE.md ]`'
  # The reworded title is its second was: line; the first is a session line joined into it.
  board "$(printf -- '%s\n%s\n  was: docs(docs): sketch the module map #from/sess-1\n  was: chore(docs): An architecture doc #size/s' "$row" "$fr")"
  parses "$row" 'write the design notes' docs
  parses '- [ ] docs(docs): sketch the module map #from/sess-1' 'sketch the module map' docs
  parses '- [ ] chore(docs): An architecture doc #size/s' 'An architecture doc' docs
  run "$CHECK" shooter --systems --file
  assert_success
  assert_line --regexp '^closed +docs +An architecture doc$'
  assert_line 'file: shooter systems: 1 failing, 0 filed, 0 already open, 1 closed or dropped, 0 met and closed'
  assert_not_called 'ptask'
  # NEGATIVE CONTROL: with no was: line, neither its title nor its from line (an old Check cell)
  # names the gap, so it is filed.
  board "$(printf -- '%s\n%s' "$row" "$fr")"
  run "$CHECK" shooter --systems --file
  assert_success
  assert_line --regexp '^filed +docs +An architecture doc$'
  # The stage rollup reads the same twins: a dropped stage row held by its was: line is not listed.
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  local srow='- [x] chore(beta): keep a release log #of/sh-1 #size/s <!-- id:sh-3 dropped: not this year -->'
  board "$(printf -- '%s\n%s\n  was: chore(beta): A changelog #size/s' "$srow" "$(from '[ -f HISTORY.md ]')")"
  parses "$srow" 'keep a release log'
  parses '- [ ] chore(beta): A changelog #size/s'
  : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" shooter --file
  assert_success
  assert_line --regexp '^closed +beta +A changelog$'
  assert_not_called 'ptask'
}

@test "file: a repo with no sheet files its systems rows on its board, each naming the repo, and one with no board exits 2" {
  write_systems_doc
  mkdir -p "$HOME/tool"
  jq --arg r "$HOME/tool" '.paths[$r] = "tool-canon" | .trackers["tool-canon"] = {type: "infra"}' "$PROJECT_MAP_FILE" > "$HOME/map.new" && mv "$HOME/map.new" "$PROJECT_MAP_FILE"
  # NEGATIVE CONTROL: no `board` key, so there is no sheet to file on.
  run "$CHECK" tool-canon --systems --file
  assert_failure 2
  assert_output --partial 'has no lab sheet and no project-map board to file rows on'
  assert_not_called 'ptask'
  jq '.trackers["tool-canon"].board = "shooter"' "$PROJECT_MAP_FILE" > "$HOME/map.new" && mv "$HOME/map.new" "$PROJECT_MAP_FILE"
  epics '[{"id":"sh-5","system":"docs","title":"docs for shooter"}]'
  run "$CHECK" tool-canon --systems --file
  assert_success
  assert_line --regexp '^filed +docs +tool-canon: An architecture doc$'
  assert_called 'notes ptask shooter --owner agent add chore(docs): tool-canon: An architecture doc #of/sh-5 #size/s --detail'
  assert_called 'from project-stage-check tool-canon --file, tool-canon: systems.md docs'
  assert_not_called 'ptask tool-canon'
  # A second run finds its row open, and files nothing.
  row='- [ ] chore(docs): tool-canon: An architecture doc #of/sh-5 #size/s <!-- id:sh-9 -->'
  board "$(printf -- '%s\n  from project-stage-check tool-canon --file, tool-canon: systems.md docs, check: `[ -f docs/architecture.md ]`' "$row")"
  parses "$row" 'tool-canon: An architecture doc' docs
  : > "$NOTES_FIXTURE/calls.log"
  run "$CHECK" tool-canon --systems --file
  assert_success
  assert_line --regexp '^open +docs +tool-canon: An architecture doc$'
  assert_not_called 'add chore(docs): tool-canon: An architecture doc'
  # Once the check passes, the row on the board closes.
  mkdir -p "$HOME/tool/docs"; : > "$HOME/tool/README.md"; : > "$HOME/tool/docs/architecture.md"
  run "$CHECK" tool-canon --systems --file
  assert_success
  assert_line --regexp '^met +sh-9 +tool-canon: An architecture doc$'
  assert_called 'notes ptask shooter --owner agent done sh-9'
}

@test "file: --json keeps the report on stderr and prints the check of its target with the rows it filed" {
  # Declared dev, but an open beta epic raises the target past alpha: the JSON says beta.
  epics '[{"id":"sh-1","system":"stage","title":"beta for shooter"}]'
  board_row '- [ ] chore(beta): A changelog #of/sh-1 #size/s <!-- id:sh-2 -->'
  mkdir -p "$LAB/agent/versions"
  printf -- '- [x] chore(beta): A changelog #size/s <!-- id:sh-3 dropped: twin -->\n- [x] feat(ui): hand work <!-- id:sh-4 -->\n' > "$LAB/agent/versions/v0.0.9.md"
  parses '- [x] chore(beta): A changelog #size/s <!-- id:sh-3 dropped: twin -->'
  # NEGATIVE CONTROL: a human-sheet twin and an agent row of another title count as neither.
  printf -- '- [ ] chore(beta): A changelog <!-- id:sh-5 -->\n' >> "$LAB/README.md"
  parses '- [ ] chore(beta): A changelog <!-- id:sh-5 -->'
  run --separate-stderr "$CHECK" shooter --file --json
  assert_success
  [[ "$stderr" == *'file: shooter #beta: 1 failing, 0 listed, 0 held by their own row, 1 closed or dropped'* ]]
  run jq -c '[.stage, .met, .total, .fail, .blocks, .filed_open, .filed_closed]' <<<"$output"
  assert_output '["beta",4,7,1,false,1,1]'
  assert_not_called 'ptask'
  # Systems mode prints its own check, the row it filed counted open.
  write_systems_doc
  run --separate-stderr "$CHECK" shooter --systems --file --json
  assert_success
  jq -e 'has("systems") and .filed_open == 1 and .filed_closed == 0' <<<"$output"
  [[ "$stderr" == *'file: shooter systems:'* ]]
}

@test "file: an unknown project exits 2, with --json too and nothing on stdout" {
  run "$CHECK" nobody --file
  assert_failure 2
  run --separate-stderr "$CHECK" nobody --file --json
  assert_failure 2
  assert_output ''
}

@test "stages.md: a game's design doc is read at the repo root on origin/HEAD, whatever the default branch is called" {
  real_row 'draft | game | A pitch in the lab'
  mkdir -p "$LAB/docs" "$REPO/docs/games"; printf '# idea\n' > "$LAB/docs/idea.md"
  printf '# shooter\n' > "$REPO/docs/games/shooter.md"
  git -C "$REPO" init -q -b develop
  git -C "$REPO" add -A && git -C "$REPO" -c user.name=t -c user.email=t@t commit -qm docs
  git clone -q --bare "$REPO" "$HOME/origin.git"
  git -C "$REPO" remote add origin "$HOME/origin.git"
  git -C "$REPO" fetch -q origin && git -C "$REPO" remote set-head origin -a >/dev/null
  rm "$REPO/docs/games/shooter.md"
  # NEGATIVE CONTROL: the row read origin/main, which a develop repo has not got.
  run "$CHECK" shooter --stage draft
  assert_line --regexp '^PASS +draft +A pitch in the lab'
  git -C "$REPO" remote remove origin
  run "$CHECK" shooter --stage draft
  assert_line --regexp '^FAIL +draft +A pitch in the lab'
  printf '# shooter\n' > "$REPO/docs/games/shooter.md"
  run "$CHECK" shooter --stage draft
  assert_line --regexp '^PASS +draft +A pitch in the lab'
}

@test "stages.md: the incident runbook needs how to tell it is down, who is paged and the rollback" {
  real_row 'prod | base | An incident runbook'
  d="$REPO/Assets/Games/Shooter/docs/operations"; mkdir -p "$d"
  printf '# Runbook\n\n## Rollback\n\nRedeploy the last tag.\n' > "$d/runbook.md"
  run "$CHECK" shooter --stage prod
  # NEGATIVE CONTROL: a runbook that is only a rollback is not met.
  assert_line --regexp '^FAIL +prod +An incident runbook'
  printf '# Runbook\n\n## Is it down\n\nThe health watch goes red.\n\n## Who is paged\n\nThe owner, by agent-notify.\n\n## Rollback\n\nRedeploy the last tag.\n' > "$d/runbook.md"
  run "$CHECK" shooter --stage prod
  assert_line --regexp '^PASS +prod +An incident runbook'
  # Two words pass the same as "rollback".
  sed -i 's/^## Rollback$/## Roll back/' "$d/runbook.md"
  run "$CHECK" shooter --stage prod
  assert_line --regexp '^PASS +prod +An incident runbook'
}

@test "stages.md: privacy and terms are met by files of those names or by a route named exactly privacy or terms" {
  real_row 'beta | app | Published privacy and terms'
  jq '.trackers.shooter.type = "app"' "$PROJECT_MAP_FILE" > "$HOME/map.json" && mv "$HOME/map.json" "$PROJECT_MAP_FILE"
  s="$REPO/Assets/Games/Shooter"; mkdir -p "$s/docs/legal"
  printf '# Privacy\n' > "$s/docs/legal/PRIVACY.md"; printf '# Terms\n' > "$s/docs/legal/TERMS.md"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^PASS +beta +Published privacy and terms'
  rm -r "$s/docs/legal"
  d="$s/web/src"; mkdir -p "$d/app/privacy" "$d/app/terms" "$d/app/account/privacy-settings"
  printf 'export default function P() {}\n' > "$d/app/privacy/page.tsx"
  printf 'export default function T() {}\n' > "$d/app/terms/layout.tsx"
  printf 'export default function S() {}\n' > "$d/app/account/privacy-settings/page.tsx"
  run "$CHECK" shooter --stage beta
  # NEGATIVE CONTROL: a terms route with only a layout is not a page.
  assert_line --regexp '^FAIL +beta +Published privacy and terms'
  # NEGATIVE CONTROL: a settings screen whose route only starts with privacy is not the policy.
  rm -r "$d/app/privacy"
  printf 'export default function T() {}\n' > "$d/app/terms/page.tsx"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +Published privacy and terms'
  # A pages-router index route counts the same as an app-router page.
  mkdir -p "$d/pages/privacy"; printf 'export default function P() {}\n' > "$d/pages/privacy/index.tsx"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^PASS +beta +Published privacy and terms'
}

@test "stages.md: the STATUS row passes a status under 14 days old and fails an older or missing one" {
  real_row 'beta | base | A STATUS line under 14 days old'
  date -d '3 days ago' +%F > "$NOTES_FIXTURE/status-date.shooter"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^PASS +beta +A STATUS line under 14 days old$'
  # NEGATIVE CONTROL: before this row had a predicate it was TODO whatever the date.
  date -d '20 days ago' +%F > "$NOTES_FIXTURE/status-date.shooter"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +A STATUS line under 14 days old$'
  rm "$NOTES_FIXTURE/status-date.shooter"
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +A STATUS line under 14 days old$'
}

@test "stages.md: a game needs its build profile and a play test class; the whole-repo playground passes" {
  real_row 'dev | game | A build profile in'
  git -C "$REPO" init -q
  run "$CHECK" shooter --stage dev
  assert_line --regexp '^FAIL +dev +A build profile'
  mkdir -p "$REPO/config/games" "$REPO/Assets/Playground/Tests/Runtime"
  printf '{}\n' > "$REPO/config/games/shooter.json"
  run "$CHECK" shooter --stage dev
  assert_line --regexp '^FAIL +dev +A build profile'
  printf 'class ShooterArenaPlayTests {}\n' > "$REPO/Assets/Playground/Tests/Runtime/ShooterArenaPlayTests.cs"
  git -C "$REPO" add -A
  run "$CHECK" shooter --stage dev
  assert_line --regexp '^PASS +dev +A build profile'
  # The playground project is the repo itself; its games carry the row on their own projects.
  rm "$REPO/config/games/shooter.json"
  jq --arg r "$REPO" '.trackers["games-canon"] += {lab: "personal", type: "game"}' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  mkdir -p "$ROOTS/games-canon"; printf '# games\nVersion: v0.1.0 #dev\n' > "$ROOTS/games-canon/README.md"; printf '# g\n' > "$ROOTS/games-canon/summary.md"
  run "$CHECK" games-canon --stage dev
  assert_line --regexp '^PASS +dev +A build profile'
}

@test "stages.md: no draft or dev row reads where a project deploys (a deploy is not the app being live)" {
  # Every real draft and dev row, run for a project with a prod deploy: none may ask release-state,
  # the only source of deploy facts, so none can cap where a project deploys.
  { printf '# Stages\n\n## Requirements\n\n| Stage | Applies | Requirement | Check | Dept |\n|---|---|---|---|---|\n'
    grep -E '^\| (draft|dev) \|' "$REPO_ROOT/.local/src/docs/stages.md"; echo; real_depts; } > "$STAGES_DOC"
  rs_stub '{"shooter": {"stage": "draft", "rungs": ["prod"]}}'
  printf '#!/usr/bin/env bash\ntouch "%s"\ncat "%s"\n' "$SANDBOX/rs.asked" "$SANDBOX/rs.json" > "$SANDBOX/bin/release-state"
  for stage in draft dev; do run "$CHECK" shooter --stage "$stage"; done
  [ ! -e "$SANDBOX/rs.asked" ]
  # Negative control: the alpha rung row does ask, so the marker would have caught a draft one.
  real_row 'alpha | game, app | A private target live'
  run "$CHECK" shooter --stage alpha
  [ -e "$SANDBOX/rs.asked" ]
}

@test "stages.md: each deploy rung row passes only when a live target serves that rung" {
  real_row 'alpha | game, app | A private target live'
  rs_stub '{"shooter": {"stage": "alpha", "rungs": ["prod"]}}'
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A private target live'
  rs_stub '{"shooter": {"stage": "alpha", "rungs": ["alpha", "prod"]}}'
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +A private target live'
  real_row 'beta | store | Its external tester channel live'
  run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +Its external tester channel live'
  real_row 'prod | game, app | Live on a public channel'
  run "$CHECK" shooter --stage prod
  assert_line --regexp '^PASS +prod +Live on a public channel'
}

# Shooter's root is Assets/Games/Shooter in $REPO, so its id is shooter.
@test "stages.md: a game's title screen, icon and splash, taste and rating rows read its own files" {
  local root="$REPO/Assets/Games/Shooter"
  export SYSTEMS_DOC="$REPO_ROOT/.local/src/docs/systems.md" PATH="$REPO_ROOT/.local/bin:$PATH"
  for r in 'alpha | game | A title screen' 'alpha | game | An app icon and splash' 'alpha | game | A written taste' 'beta | game | Content rating done'; do
    real_row "$r"
    run "$CHECK" shooter --stage beta
    assert_line --regexp "^FAIL +[a-z]+ +${r##*| }"
  done
  mkdir -p "$root/Resources/Games" "$REPO/config/games" "$REPO/Assets/Br" "$REPO/docs/games" "$REPO/store/shooter"
  printf '{"standalone": true, "titleScreen": {"modes": [{"label": "Play", "game": "shooter"}]}}\n' > "$root/Resources/Games/shooter.json"
  printf '{"branding": {"icon": "Assets/Br/icon.png", "splash": ["Assets/Br/splash.png", "Assets/Br/splash2.png"]}}\n' > "$REPO/config/games/shooter.json"
  touch "$REPO/Assets/Br/icon.png" "$REPO/Assets/Br/splash.png" "$REPO/Assets/Br/splash2.png"
  printf '# Shooter: look\n\n## Taste\n\nDraft\n' > "$REPO/docs/games/shooter-look.md"
  printf '{"rating": {"answers": {"violence": "fantasy"}}}\n' > "$REPO/store/shooter/game.json"
  for r in 'alpha | game | A title screen' 'alpha | game | An app icon and splash' 'alpha | game | A written taste' 'beta | game | Content rating done'; do
    real_row "$r"
    run "$CHECK" shooter --stage beta
    assert_line --regexp "^PASS +[a-z]+ +${r##*| }"
  done
  # NEGATIVE CONTROLS: no repo at all, a title screen with no modes, the second splash missing, empty answers.
  jq 'del(.trackers.shooter.repo, .trackers.shooter.path)' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && cp "$PROJECT_MAP_FILE" "$PROJECT_MAP_FILE.keep" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  for r in 'alpha | game | A title screen' 'alpha | game | An app icon and splash' 'alpha | game | A written taste' 'beta | game | Content rating done'; do
    real_row "$r"
    run "$CHECK" shooter --stage beta
    assert_line --regexp "^FAIL +[a-z]+ +${r##*| }"
  done
  mv "$PROJECT_MAP_FILE.keep" "$PROJECT_MAP_FILE"
  printf '{"standalone": true, "titleScreen": {"modes": []}}\n' > "$root/Resources/Games/shooter.json"
  real_row 'alpha | game | A title screen'; run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A title screen'
  rm "$REPO/Assets/Br/splash2.png"
  real_row 'alpha | game | An app icon and splash'; run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +An app icon and splash'
  printf '{"rating": {"answers": {}}}\n' > "$REPO/store/shooter/game.json"
  real_row 'beta | game | Content rating done'; run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +Content rating done'
}

# DodginBalls keeps its own game file standalone:false and boots its title from dodgeball-match, a
# game in a shared stage folder that its build profile names as titleGame.
@test "stages.md: the title screen row follows the build profile's titleGame anywhere under Assets" {
  local own="$REPO/Assets/Games/Shooter/Resources/Games" title="$REPO/Assets/Stages/Arena/Resources/Games"
  mkdir -p "$own" "$title" "$REPO/config/games"
  printf '{"standalone": false}\n' > "$own/shooter.json"
  printf '{"standalone": true, "titleScreen": {"modes": [{"label": "Play", "game": "shooter-match"}]}}\n' > "$title/shooter-match.json"
  printf '{"standalone": true, "titleScreen": {"modes": []}}\n' > "$title/shooter-match.json.meta"
  real_row 'alpha | game | A title screen'
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A title screen'
  printf '{"titleGame": "shooter-match"}\n' > "$REPO/config/games/shooter.json"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +A title screen'
  # NEGATIVE CONTROLS: a title game with no modes, a second copy of it, a title game that is not there.
  printf '{"standalone": true, "titleScreen": {"modes": []}}\n' > "$title/shooter-match.json"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A title screen'
  printf '{"standalone": true, "titleScreen": {"modes": [{"label": "Play"}]}}\n' > "$title/shooter-match.json"
  mkdir -p "$REPO/Assets/Stages/Copy/Resources/Games" && cp "$title/shooter-match.json" "$REPO/Assets/Stages/Copy/Resources/Games/"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A title screen'
  rm -r "$REPO/Assets/Stages/Copy"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +A title screen'
  printf '{"titleGame": "shooter-gone"}\n' > "$REPO/config/games/shooter.json"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A title screen'
}

@test "stages.md: the store listing row reads a game's listing.json or an app's metadata.yaml" {
  export SYSTEMS_DOC="$REPO_ROOT/.local/src/docs/systems.md" PATH="$REPO_ROOT/.local/bin:$PATH"
  real_row 'alpha | store | Its store listing'
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +Its store listing'
  # NEGATIVE CONTROL: a listing with no name or title is a scaffold, not a listing.
  mkdir -p "$REPO/store/shooter/steam"; printf '{}\n' > "$REPO/store/shooter/steam/listing.json"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +Its store listing'
  printf '{"name": "Shooter"}\n' > "$REPO/store/shooter/steam/listing.json"
  mkdir -p "$REPO/store/shooter/play"; printf '{"title": "Shooter"}\n' > "$REPO/store/shooter/play/listing.json"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +Its store listing'
  # A store app (a play target): its listing is mobile/metadata.yaml in its own folder.
  jq '.trackers.shooter.type = "app" | .trackers.shooter.targets = [{"id": "shooter-play", "where": "play", "live": {"play": {}}}]' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  rm -r "$REPO/store"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +Its store listing'
  mkdir -p "$REPO/Assets/Games/Shooter/mobile"; touch "$REPO/Assets/Games/Shooter/mobile/metadata.yaml"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +Its store listing'
  printf 'title: Shooter\n' > "$REPO/Assets/Games/Shooter/mobile/metadata.yaml"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +Its store listing'
}

@test "stages.md: an app's icon and splash, brand sheet and a UI audit under 90 days" {
  jq '.trackers.shooter.type = "app"' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  local root="$REPO/Assets/Games/Shooter"
  mkdir -p "$root/mobile/assets" "$root/docs" "$REPO/docs/plans"
  printf '{"expo": {"icon": "./assets/icon.png", "splash": {"image": "./assets/splash.png"}}}\n' > "$root/mobile/app.json"
  touch "$root/mobile/assets/icon.png"
  real_row "alpha | app | A mobile app's icon"; run "$CHECK" shooter --stage alpha
  assert_line --regexp "^FAIL +alpha +A mobile app's icon"
  touch "$root/mobile/assets/splash.png"; run "$CHECK" shooter --stage alpha
  assert_line --regexp "^PASS +alpha +A mobile app's icon"
  real_row 'alpha | app | A brand sheet'
  printf '# Brand\n\n## Palette\n' > "$root/docs/brand.md"; run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +A brand sheet'
  printf '\n## Logo\n' >> "$root/docs/brand.md"; run "$CHECK" shooter --stage alpha
  assert_line --regexp '^PASS +alpha +A brand sheet'
  real_row 'beta | app | A UI polish pass'
  touch "$REPO/docs/plans/$(date -d '120 days ago' +%F)_Shooter_ui_audit.md"; run "$CHECK" shooter --stage beta
  assert_line --regexp '^FAIL +beta +A UI polish pass'
  touch "$REPO/docs/plans/$(date -d '10 days ago' +%F)_Shooter_ui_audit.md"; run "$CHECK" shooter --stage beta
  assert_line --regexp '^PASS +beta +A UI polish pass'
}

@test "Applies store: an app with no store target skips the store rows; a play target brings them in" {
  export SYSTEMS_DOC="$REPO_ROOT/.local/src/docs/systems.md" PATH="$REPO_ROOT/.local/bin:$PATH"
  jq '.trackers.shooter.type = "app"' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  real_row 'alpha | store | Its store listing'
  run "$CHECK" shooter --stage alpha
  refute_line --partial 'Its store listing'
  run "$CHECK" shooter --system store
  assert_failure 2
  assert_output --partial 'does not apply'
  # NEGATIVE CONTROL: a play target makes it a store project, so the row runs and fails.
  jq '.trackers.shooter.targets = [{"id": "shooter-play", "channel": "internal", "where": "play", "live": {"play": {}}}]' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter --stage alpha
  assert_line --regexp '^FAIL +alpha +Its store listing'
  run "$CHECK" shooter --list
  assert_line --regexp '^store'
}

@test "Applies store: an unreadable target fails the check with exit 2, never a silent skip" {
  jq '.trackers.shooter.type = "app" | .trackers.shooter.targets = [{"id": "bad", "live": "play"}]' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.new" && mv "$PROJECT_MAP_FILE.new" "$PROJECT_MAP_FILE"
  run "$CHECK" shooter --stage alpha
  assert_failure 2
  assert_output --partial 'cannot read the targets of "shooter"'
}

@test "--requirements lists every Requirements row with its check kind, for no project" {
  run "$CHECK" --requirements --json
  assert_success
  run jq -c '[.enforced_from, (.requirements | length)]' <<<"$output"
  assert_output '["2026-11-19",8]'
  run bash -c '"$0" --requirements --json | jq -r ".requirements[] | [.stage, (.applies | join(\",\")), .kind, .requirement] | @tsv"' "$CHECK"
  assert_line --index 0 "$(printf 'draft\tbase\tpredicate\tA lab sheet')"
  assert_line --index 4 "$(printf 'alpha\tbase\thuman\tPlays start to finish')"
  assert_line --index 5 "$(printf 'alpha\tbase\tnot-yet\tA deploy workflow')"
  # An escaped pipe stays one cell and one predicate.
  assert_line --index 6 "$(printf 'alpha\tbase\tpredicate\tA cell with a | pipe')"
  refute_output --partial 'outside Requirements'
}

@test "--requirements names only the backticked skills that exist, and a check that names one never runs" {
  export SKILLS_DIR="$HOME/skills"
  mkdir -p "$SKILLS_DIR/docs-write" "$SKILLS_DIR/half-made"
  printf -- '---\nname: docs-write\n---\n' > "$SKILLS_DIR/docs-write/SKILL.md"
  cat >> "$STAGES_DOC" <<'EOF2'

## Requirements

| dev | app, store | A brand sheet, by `docs-write`, `docs-write` again, `half-made` and `no-such-skill` | `regen-anchor.sh` marks it `STALE` | engineering |
EOF2
  run bash -c '"$0" --requirements --json | jq -c ".requirements[-1] | [.applies, .kind, .skills]"' "$CHECK"
  assert_success
  # NEGATIVE CONTROL: a dir with no SKILL.md and an unknown name are not skills; a cell of two
  # code spans names a check, so it is not-yet, never a predicate.
  assert_output '[["app","store"],"not-yet",["docs-write"]]'
}

@test "--requirements keeps an empty cell in its column" {
  cat >> "$STAGES_DOC" <<'EOF2'

## Requirements

| beta |  | A row whose Applies cell is empty | `true` | ops |
EOF2
  run bash -c '"$0" --requirements --json | jq -c ".requirements[-1] | [.applies, .kind, .requirement, .check]"' "$CHECK"
  assert_success
  # NEGATIVE CONTROL: read on tabs, the empty cell collapsed and the requirement became Applies.
  assert_output '[[],"predicate","A row whose Applies cell is empty","`true`"]'
}

@test "--requirements takes no project, and a doc with no Requirements rows exits 2" {
  run "$CHECK" shooter --requirements
  assert_failure 2
  assert_output --partial 'takes no project'
  printf '# Stages\n' > "$STAGES_DOC"
  run "$CHECK" --requirements
  assert_failure 2
  assert_output --partial 'no Requirements rows'
}
