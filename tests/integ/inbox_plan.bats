#!/usr/bin/env bats
# notes inbox-plan: an Inbox line triage left for the planner is filed as its planned row, through
# `notes ptask --exact file --as` and `ptask add` only.
#
# The real notes against a sandbox vault, as tests/integ/inbox_triage/*.bats: the CI rust job builds notes
# and sets NOTES_BIN; without it every case skips.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/lab_sheet'
  sandbox_init basic
  agent_conf_seed
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"   # the tools this drives ask `agent-hold` by name (stage and runners holds), on the sandbox HOME; notes reads none
  PLAN=plan
  PROJ="$HOME/.notes/lab/projects/current"
  SHEET="$PROJ/scratch/README.md"
  mkdir -p "$PROJ/scratch" "$HOME/.config/notes" "$SANDBOX/code/scratch"
  : >"$PROJ/scratch/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  printf '{"paths": {"%s": "scratch"}, "trackers": {"scratch": {"code": "sc"}}}\n' "$SANDBOX/code/scratch" >"$PROJECT_MAP_FILE"
  export INBOX_PLAN_CMD=model-stub
  printf '#!/usr/bin/env bash\necho called >> "$NOTES_FIXTURE/model.log"\nfor a; do case "$a" in *"not yet a row:"*) echo "the prompt came as an argument" >\&2; exit 64 ;; esac; done\n{ printf "%%s\\n" "$@"; cat; } > "$NOTES_FIXTURE/args.txt"\nn="$(wc -l <"$NOTES_FIXTURE/model.log")"; f="$NOTES_FIXTURE/model.out.$n"; [ -f "$f" ] || f="$NOTES_FIXTURE/model.out"\ncat "$f" 2>/dev/null\nrc="$(sed -n "$(wc -l <"$NOTES_FIXTURE/model.log")p" "$NOTES_FIXTURE/model.rc" 2>/dev/null)"\nexit "${rc:-0}"\n' >"$SANDBOX/bin/model-stub"
  chmod +x "$SANDBOX/bin/model-stub"
}

# sheet <task lines> [<inbox lines>]: scratch's sheet, its `## Inbox` holding <inbox lines>, the agent's rows
# (agent_sheet) after its tasks.
# plan <flags>: the planner on the repo's prompt, which the sandbox HOME does not stow.
plan() { notes inbox-plan --prompt "$REPO_ROOT/.config/inbox-plan/prompt.md" "$@"; }
sheet() { lab_sheet "${2:-}" "$1" "${AGENT_SHEET:-}"; }
answer() { { echo INBOX-PLAN-START; echo "$1"; echo INBOX-PLAN-END; } >"$NOTES_FIXTURE/model.out"; }
# answers <json>...: one answer per model call, in order; a call past the list gets answer's.
answers() { local i=0 a; for a; do i=$((i + 1)); { echo INBOX-PLAN-START; echo "$a"; echo INBOX-PLAN-END; } >"$NOTES_FIXTURE/model.out.$i"; done; }
record() { cat "$HOME/.local/state/notes/ingest.jsonl" 2>/dev/null; }
inbox() { notes ptask scratch inbox --json | jq -r '.[].text'; }
# leave <words> [<lane>]: record each Inbox line holding <words> as left for the planner, the record
# inbox-triage's leave_for_plan writes.
leave() {
  local t
  while IFS= read -r t; do
    notes ingest record --action left --from scratch --why "plan: lane ${2:-human}; needs a plan" -- "$t" >/dev/null
  done < <(inbox | grep -F -- "$1")
}
# planned_id: the row the newest planned record names.
planned_id() { record | jq -r 'select(.action == "planned") | .id' | tail -n 1; }

@test "a board whose open rows pass 128 KiB is still planned: the prompt goes on stdin" {
  # 2026-11-12: ask-sweep's call outgrew one argument (E2BIG, exit 126) on agent-runtime's 780 rows.
  # One awk, not a subshell and a seq per row: with those 6000 forks this test took 10 s on a quiet runner and 239 s on a loaded one (ar-10327).
  rows="$(awk -v pad="$(printf 'x%.0s' {1..90})" 'BEGIN { for (i = 1; i <= 3000; i++) printf "- [ ] fix(ui): row %d %s <!-- id:sc-%d -->\\n", i, pad, i + 10 }')"
  sheet "$rows" '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  [ "$(wc -c < "$NOTES_FIXTURE/args.txt")" -gt 131072 ] || fail "the fixture never passed the argument cap"
}

@test "a line left for the planner is filed as its planned row with goal, approach, checks and split rows; no #plan" {
  sheet '- [ ] fix(ui): the menu flickers #low <!-- id:sc-2 -->\n' '- brand kit for the studio #high\n  for the spring show\n- the save button is grey\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit #high #plan", "goal": "one kit with logo, colors and type", "approach": ["collect the assets", "write the guide"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m", "feat(brand): the logo set #size/s"]}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1, split into 2 rows, refused 0'
  grep -qF "type one of $("$NOTES_BIN" row types)," "$NOTES_FIXTURE/args.txt" || fail "the row types never reached the model"
  id="$(planned_id)"
  [ -n "$id" ] && [ "$id" != sc-2 ] || fail "no planned row recorded: $(record)"
  run cat "$SHEET"
  assert_output --regexp "- \[ \] feat\(brand\): a brand kit .*#size/l .*id:$id "
  refute_output --partial '#plan'
  assert_output --partial '  goal: one kit with logo, colors and type'
  assert_output --partial '  approach: collect the assets'
  assert_output --partial '  check: the guide renders'
  assert_output --partial "  split: 2 rows under $id"
  assert_output --regexp "docs\(brand\): the brand guide #size/m .*#of/$id"
  # Off the Inbox; a line nobody left for the planner stays (negative control).
  run inbox
  refute_output --partial 'brand kit'
  assert_output --partial 'the save button is grey'
  grep -q "The person's line, not yet a row: brand kit for the studio #high" "$NOTES_FIXTURE/args.txt" || fail "the line never reached the model"
  grep -q 'for the spring show' "$NOTES_FIXTURE/args.txt" || fail "its details never reached the model"
  grep -q 'sc-2	fix(ui): the menu flickers' "$NOTES_FIXTURE/args.txt" || fail "the open rows never reached the model"
  grep -qx -- '--add-dir' "$NOTES_FIXTURE/args.txt" || fail "the code was not offered"
  grep -qx "$SANDBOX/code/scratch" "$NOTES_FIXTURE/args.txt"
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 1
  run record
  assert_output --regexp "\"action\":\"planned\".*\"id\":\"$id\""
  assert_output --partial 'split into 2 rows'
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
  # The same words typed again are a new line: the planned record ended the old left one.
  sed -i '/^## Inbox/a - brand kit for the studio #high' "$SHEET"
  run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 1
  grep -q 'brand kit' <<<"$(inbox)" || fail "the new line left the Inbox"
}

@test "the line's own #after/ gate rides on the row the model wrote without it" {
  sheet '' '- the menu lags #after/123\n'
  leave 'menu lags'
  answer '{"row": "fix(ui): the menu lags", "goal": "no lag", "approach": ["profile"], "checks": ["60 fps"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  assert_output --regexp 'fix\(ui\): the menu lags .*#after/123'
}

@test "a session's critical line keeps its #why/ on the row the model wrote without it, so the gate files it (negative control: the row's own reason stays)" {
  sheet '' '- #agent #from/abcdef01 the menu crashes on resume #why/runtime-fault #high\n- #agent #from/abcdef01 the menu flickers #why/runtime-fault #high\n'
  leave 'menu crashes' agent
  leave 'menu flickers' agent
  answers '{"row": "fix(ui): the menu survives resume #high", "goal": "no crash", "approach": ["guard"], "checks": ["resume 20 times"], "size": "s", "split": []}' \
    '{"row": "fix(ui): the menu draws once #high #why/red-main", "goal": "no flicker", "approach": ["one draw"], "checks": ["60 fps"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  run notes ptask scratch --owner agent list
  assert_output --partial 'fix(ui): the menu survives resume #why/runtime-fault #size/s #owner/agent'
  assert_output --partial 'fix(ui): the menu draws once #why/red-main #size/s #owner/agent'
}

@test "each row split from a critical line keeps the line's #why/ and #after/ (ar-8462; negative control: a split row's own reason stays)" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}' # the runner's own rows, which the board takes, as ar-6670's case
  agent_sheet ''
  sheet '' '- #agent #from/abcdef01 the brand kit export crashes #why/runtime-fault #high #after/123\n'
  leave 'brand kit export' agent
  answer '{"row": "fix(brand): the kit export survives #high", "goal": "the export runs", "approach": ["split the export"], "checks": ["it exports"], "size": "m", "split": [{"row": "fix(brand): the guide exports #size/s #high", "goal": "the guide exports", "check": "the guide pdf opens"}, {"row": "fix(brand): the logo set exports #size/s #high #why/red-main", "goal": "the logos export", "check": "the logo zip opens"}]}'
  AGENTCTL_NAME=inbox-plan run "$PLAN"
  assert_success
  assert_output --partial 'planned 1, split into 2 rows, refused 0'
  # Line by line: a regexp's . matches a newline, so a whole-output match would run into the next row.
  run cat "$SHEET"
  assert_line --regexp '^- \[ \] fix\(brand\): the guide exports .*#why/runtime-fault .*#of/sc-1'
  assert_line --regexp '^- \[ \] fix\(brand\): the logo set exports .*#why/red-main .*#of/sc-1'
  refute_line --regexp 'the logo set exports .*#why/runtime-fault'
  # The line's #after/ gate holds each part of the work, as row_checked gives every split row.
  assert_line --regexp 'the guide exports .*#after/123'
  assert_line --regexp 'the logo set exports .*#after/123'
}

@test "a planned line whose row twins an open row joins it and is not filed twice" {
  sheet '- [ ] fix(ui): the menu flickers <!-- id:sc-2 -->\n' '- the menu flickers again\n'
  leave 'menu flickers'
  answer '{"row": "fix(ui): the menu flickers", "goal": "no flicker", "approach": ["trace it"], "checks": ["it is still"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'joined open row sc-2'
  assert_equal "$(grep -c 'fix(ui): the menu flickers' "$SHEET")" 1
  run record
  assert_output --regexp '"action":"planned".*"id":"sc-2".*twin of open row sc-2'
}

@test "a line the model names the twin of an open row joins that row and leaves the Inbox, never refused (ar-12951)" {
  # 2026-12-31: a session's line with no #from/ was refused "needs info: already an open row" and, read as the person's want, stayed in the Inbox for good.
  sheet '- [ ] fix(deploy): a compiling host waits for CI #owner/agent <!-- id:sc-7 -->\n' '- [ ] fix(deploy): a compiling host waits for CI build #owner/agent #agent\n'
  leave 'compiling host' agent
  answer '{"twin": "sc-7", "refuse": "already an open row: sc-7"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'joined open row sc-7'
  assert_equal "$(inbox)" ""
  run record
  assert_output --regexp '"action":"planned".*"id":"sc-7".*twin of open row sc-7'
  refute_output --partial '"action":"refused"'
}

@test "a twin the model names whose words the board's twin check does not match is not joined: the person's line stays (ar-12951)" {
  sheet '- [ ] fix(deploy): the rollout page shows the wrong version #owner/agent <!-- id:sc-8 -->\n' '- [ ] fix the deploy flake #owner/agent #agent\n'
  leave 'deploy flake' agent
  answer '{"twin": "sc-8", "refuse": "already an open row: sc-8"}'
  run "$PLAN"
  refute_output --partial 'joined open row'
  assert_equal "$(inbox)" "fix the deploy flake #owner/agent #agent"
}

@test "a twin the model names that is no open row of the line's board is not joined (ar-12951)" {
  sheet '- [x] fix(ui): the menu flickers <!-- id:sc-2 -->\n' '- the menu flickers again\n'
  leave 'menu flickers'
  answer '{"twin": "sc-2", "refuse": "already done as sc-2"}'
  run "$PLAN"
  refute_output --partial 'joined open row'
  run record
  assert_output --regexp '"action":"refused".*already done as sc-2'
}

@test "a line that leaves the Inbox while the model plans it is skipped, not refused, and the pass does not fail (ar-12303)" {
  # 2026-12-30: an 18-minute pass met lines another writer had taken; `file` exited 1 and the unit failed.
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  mv "$SANDBOX/bin/model-stub" "$SANDBOX/bin/model-stub-real"
  printf '#!/usr/bin/env bash\nnotes ptask scratch inbox drop --why "taken by another writer" -- "brand kit" >/dev/null || exit 9\nexec model-stub-real "$@"\n' >"$SANDBOX/bin/model-stub"
  chmod +x "$SANDBOX/bin/model-stub"
  run "$PLAN"
  assert_success
  assert_output --partial 'left the Inbox while it was planned, not filed: a brand kit for the studio'
  assert_not_equal "$(cat "$HOME/.local/state/agentctl/inbox-plan/last-outcome" 2>/dev/null)" FAILED
  run record
  refute_output --partial '"action":"refused"'
  refute_output --partial '"action":"planned"'
}

@test "a session's line that leaves the Inbox while the model refuses it as needs info is not refused or failed (ar-12303)" {
  sheet '' '- the menu lags #from/ar-1\n'
  leave 'the menu' agent
  answer '{"goal": "", "checks": [], "refuse": "no fault named"}'
  mv "$SANDBOX/bin/model-stub" "$SANDBOX/bin/model-stub-real"
  printf '#!/usr/bin/env bash\nnotes ptask scratch inbox drop --why "taken by another writer" -- "the menu" >/dev/null || exit 9\nexec model-stub-real "$@"\n' >"$SANDBOX/bin/model-stub"
  chmod +x "$SANDBOX/bin/model-stub"
  run "$PLAN"
  assert_success
  assert_output --partial 'left the Inbox while it was planned, not refused: the menu lags'
  run record
  refute_output --partial '"action":"refused"'
}

# gated <stderr>: a notes whose `file` exits 6 (the board held it) saying <stderr>.
gated() {
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\ncase " $* " in *" file --as "*) echo "%s" >&2; exit %s ;; esac\nexec "%s" "$@"\n' "$1" "${2:-6}" "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
}

@test "a line a paused board does not take now waits in the Inbox, unrefused" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  gated 'scratch is paused for intake'
  run "$PLAN"
  assert_success
  assert_output --partial "the board's intake holds it (scratch is paused for intake); it waits in the Inbox"
  assert_output --partial '1 waiting in the Inbox'
  run record
  refute_output --partial '"action":"refused"'
  assert_output --partial 'paused: scratch: '
  grep -q 'brand kit' <<<"$(inbox)" || fail "the line left the Inbox"
}

@test "a line the intake gate's own rule refuses is kept as an improvement and leaves the Inbox, as triage keeps it (board work improve refuses is refused, BLOCKED, and dropped, ar-10738)" {
  sheet '' '- the menu lags #from/ar-1\n- the menu fails 3 of 20 opens #from/ar-1\n'
  leave 'the menu' agent
  answers '{"row": "fix(ui): the menu lags", "goal": "no lag", "approach": ["profile"], "checks": ["60 fps"], "size": "s", "split": []}' \
    '{"row": "fix(ui): the menu opens", "goal": "it opens", "approach": ["trace"], "checks": ["20 of 20"], "size": "s", "split": []}'
  gated "scratch takes a session's row only as an evidenced fault at urgent or high (critical work), a plan phase or the person's ask"
  run "$PLAN"
  assert_success
  assert_output --partial 'kept as an improvement of scratch'
  assert_output --partial 'refused 1'
  grep -q BLOCKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
  grep -q 'the menu lags' "$PROJ/scratch/improvements.md" || fail "the line was not kept as an improvement"
  run inbox
  refute_output --partial 'menu lags'
  refute_output --partial 'fails 3 of 20'
  run sed -n '/^## Dropped$/,$p' "$SHEET"
  assert_output --partial 'fails 3 of 20'
  assert_output --partial 'refused: intake gate'
  run record
  assert_output --regexp '"action":"refused".*intake gate: scratch takes a session'
  run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
}

# ar-10738: a refusal was only recorded, so a session's line sat in the Inbox until a hand review.
@test "a session's line the board's door refuses leaves the Inbox; a person's stays, and so does one too big for a row (ar-10738)" {
  sheet '' '- the menu lags #from/ar-1\n- the pause menu sticks\n- the loader stalls #size/l #from/ar-1\n'
  leave 'the' agent
  answer '{"row": "fix(ui): the menu lags", "goal": "no lag", "approach": ["profile"], "checks": ["60 fps"], "size": "s", "split": []}'
  gated "Error: not ready for the agent board: no check" 4
  run "$PLAN"
  assert_success
  assert_output --partial 'refused 3'
  run inbox
  refute_output --partial 'menu lags'
  assert_output --partial 'pause menu sticks'
  assert_output --partial 'loader stalls'
  run sed -n '/^## Dropped$/,$p' "$SHEET"
  assert_output --partial 'the menu lags'
  assert_output --partial "refused: the board's door: Error: not ready for the agent board"
}

@test "a session's line the model cannot brief leaves the Inbox (ar-10738; a person's stays, ar-7443)" {
  sheet '' '- bot routing #from/ar-1\n'
  leave 'bot routing'
  answer '{"goal": "", "checks": [], "refuse": "no fault named"}'
  run "$PLAN"
  assert_success
  run inbox
  refute_output --partial 'bot routing'
  run sed -n '/^## Dropped$/,$p' "$SHEET"
  assert_output --partial 'refused: needs info: no fault named'
}

@test "a refused line an open row waits on stays in the Inbox, so the row does not start without it (ar-10738)" {
  sheet '- [ ] feat(x): waits on the menu #size/s #outbox/ar-2 #owner/agent <!-- id:sc-5 -->\n' '- the sidebar blinks #from/ar-2\n'
  leave 'sidebar'
  answer '{"row": "fix(ui): the sidebar blinks", "goal": "steady", "approach": ["trace"], "checks": ["no blink"], "size": "s", "split": []}'
  gated "Error: not ready for the agent board: no check" 4
  run "$PLAN"
  assert_success
  assert_output --partial 'refused 1'
  run inbox
  assert_output --partial 'sidebar blinks'
}

@test "a refused line the drop does not take is not recorded, so the next pass tries again (ar-10738)" {
  sheet '' '- the menu lags #from/ar-1\n'
  leave 'the menu' agent
  answer '{"row": "fix(ui): the menu lags", "goal": "no lag", "approach": ["profile"], "checks": ["60 fps"], "size": "s", "split": []}'
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\ncase " $* " in *" inbox drop "*) exit 1 ;; *" file --as "*) echo "Error: not ready for the agent board: no check" >&2; exit 4 ;; esac\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$PLAN"
  assert_failure
  assert_output --partial 'not dropped from the Inbox; the next pass tries again'
  run record
  refute_output --partial '"action":"refused"'
}

# ar-10947: a line with no size tag the plan sized L had no shaping session and nothing else to take it.
@test "a session's line the plan sizes l with no split is tagged #size/l for its shaping session (ar-10738)" {
  sheet '' '- a brand kit for the studio #size/s #from/ar-1\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'refused 1'
  assert_equal "$(inbox)" 'a brand kit for the studio #from/ar-1 #size/l'
  run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 1
}

# agent_sheet <task lines>: scratch's sheet holding only these rows, each the agent's (`#owner/agent` ahead of
# its marker); a later `sheet` keeps them.
agent_sheet() {
  AGENT_SHEET=$(printf '%b' "$1" | sed -E '/^- \[.\] /{ /#owner\//!{ / <!--/s/ <!--/ #owner\/agent <!--/; / <!--/!s/$/ #owner\/agent/; }; }')
  sheet ''
}

# No inbox-plan code reads the daily cap (ar-8271): notes refuses a row, the plan records it.
@test "a split row the board's intake refuses stays on the plan as a held line, and the next line is still planned (ar-6670)" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}' # the runner's own rows, not a person's
  agent_sheet ''
  sheet '' '- a brand kit for the studio #high #why/blocks-work #from/ar-1\n- the menu lags #high #why/blocks-work #from/ar-1\n'
  leave 'brand kit' agent
  # notes refuses the logo split row (exit 6, not the gate's words) and takes every other write.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\ncase " $* " in *" add "*"logo set"*) echo "scratch is paused for intake" >&2; exit 6 ;; esac\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  # An agent board's door takes a split row only with its brief, and the planned row sized S or M.
  answers '{"row": "feat(brand): a brand kit #high #why/blocks-work", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "m", "split": [{"row": "docs(brand): the brand guide #size/m #high #why/blocks-work", "goal": "the guide is written", "check": "the guide renders"}, {"row": "feat(brand): the logo set #size/s #high #why/blocks-work", "goal": "the logos exist", "check": "the logo page shows them"}]}' \
    '{"row": "fix(ui): the menu lags #high #why/blocks-work", "goal": "no lag", "approach": ["profile"], "checks": ["60 fps"], "size": "s", "split": []}'
  AGENTCTL_NAME=inbox-plan run "$PLAN"
  assert_success
  assert_output --partial "split row not taken by the board's intake now: feat(brand): the logo set #size/s"
  assert_output --partial 'planned 1, split into 1 rows, refused 0'
  id="$(planned_id)"
  run cat "$SHEET"
  assert_output --regexp "docs\(brand\): the brand guide #size/m .*#of/$id"
  refute_output --regexp '^- \[ \] feat\(brand\): the logo set'
  # The lines sit under the planned row itself, not under the child whose text names its #of/.
  run awk "/id:$id[[:space:]]/ { f = 1; next } /^- \[/ { f = 0 } f" "$SHEET"
  assert_output --partial "  split: 1 rows under $id"
  assert_output --partial '  held split: feat(brand): the logo set #size/s'
  run record
  assert_output --partial "1 held by the board's intake"
  # No count holds the next line back: it is planned, and a model is asked for it.
  leave 'menu lags' agent
  AGENTCTL_NAME=inbox-plan run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  refute_output --partial 'full today'
}

@test "a plan puts its row under an open epic it names, and an epic it invents costs nothing" {
  sheet '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n' '- the gun sound is late\n'
  leave 'gun sound'
  answer '{"row": "fix(audio): the gun sound", "goal": "the gun plays on time", "approach": ["trace it"], "checks": ["it plays"], "size": "s", "split": [], "epic": "sc-9"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  assert_output --regexp 'fix\(audio\): the gun sound .*#of/sc-9 '
  grep -q 'sc-9	scratch	epic(audio): the sound pass' "$NOTES_FIXTURE/args.txt" || fail "the epics never reached the model"
  grep -q 'research design legal' "$NOTES_FIXTURE/args.txt" || fail "the split types are stale"

  sheet '' '- the gun sound is late\n'
  leave 'gun sound'
  answer '{"row": "fix(audio): the gun sound", "goal": "the gun plays on time", "approach": ["trace it"], "checks": ["it plays"], "size": "s", "split": [], "epic": "sc-404"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  refute_output --partial '#of/'
  assert_output --partial '  goal: the gun plays on time'
}

@test "a line under its standing epic is filed under the feature epic the plan names" {
  sheet '- [ ] epic(ui): ui to standard <!-- id:sc-5 -->\n- [ ] epic(ui): the pause menu #size/l <!-- id:sc-9 -->\n' '- the menu lags #of/sc-5\n'
  leave 'menu lags'
  answer '{"row": "fix(ui): the menu lags", "goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": [], "epic": "sc-9"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1, split into 0 rows, refused 0'
  run cat "$SHEET"
  assert_output --regexp 'fix\(ui\): the menu lags .*#of/sc-9 '
  refute_line --regexp 'fix\(ui\): the menu lags .*#of/sc-5'
}

@test "negative control: a line under a chosen parent (a row, or a feature epic) keeps it" {
  sheet '- [ ] epic(ui): the pause menu #size/l <!-- id:sc-9 -->\n- [ ] epic(ui): the menus #size/l <!-- id:sc-8 -->\n- [ ] feat(ui): a pause menu #size/l <!-- id:sc-2 -->\n' '- the menu lags #of/sc-2\n- the menu stutters #of/sc-9\n'
  leave 'the menu'
  answers '{"row": "fix(ui): the menu lags", "goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": [], "epic": "sc-8"}' \
    '{"row": "fix(ui): the menu stutters", "goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": [], "epic": "sc-8"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  run cat "$SHEET"
  assert_output --regexp 'fix\(ui\): the menu lags .*#of/sc-2 '
  assert_output --regexp 'fix\(ui\): the menu stutters .*#of/sc-9 '
  refute_output --partial '#of/sc-8'
}

@test "a notes with no row types asks no model and leaves the line in the Inbox" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  # Replace the link, never write through it: it points at the built binary.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$1" = row ] && exit 2\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$PLAN"
  assert_output --partial 'notes row types failed'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model was asked with no type list"
  grep -q 'brand kit' <<<"$(inbox)" || fail "the line left the Inbox"
}

@test "a size l plan with no split is refused to the person, stays in the Inbox and is not asked for again (ar-7214)" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": []}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'planned 0'
  assert_output --partial 'refused 1'
  grep -q 'brand kit' <<<"$(inbox)" || fail "the line left the Inbox"
  grep -q 'feat(brand)' "$SHEET" && fail "a refused plan was filed"
  run record
  assert_output --regexp '"action":"refused".*size l with no split'
  run "$PLAN"
  assert_output --partial 'planned 0'
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "the refused line was planned again"
}

@test "a size l plan whose split holds an l row, or one row only, is refused and files nothing (ar-7214)" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m", "feat(brand): the logo set #size/L"]}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  run record
  assert_output --regexp '"action":"refused".*split has a size l row'
  grep -q 'brand' "$SHEET" && ! grep -q 'brand kit' <<<"$(inbox)" && fail "a refused plan was filed"

  : >"$HOME/.local/state/notes/ingest.jsonl"
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m"]}'
  run "$PLAN"
  assert_failure
  run record
  assert_output --regexp '"action":"refused".*size l with no split of 2 to 6'
  grep -q 'brand kit' <<<"$(inbox)" || fail "the line left the Inbox"
}

@test "a plan that names no size, or an L plan with only blank split rows, is refused, not filed unsplit (ar-7214)" {
  sheet '' '- a brand kit for the studio\n'
  for a in '"split": []' '"size": "L", "split": ["", "  "]' '"size": "l", "split": ["docs(brand): the guide #size/m", "feat(brand): the logos #size/l, #high"]'; do
    rm -f "$HOME/.local/state/notes/ingest.jsonl"
    leave 'brand kit'
    answer "{\"row\": \"feat(brand): a brand kit\", \"goal\": \"one kit\", \"approach\": [\"collect the assets\"], \"checks\": [\"the guide renders\"], $a}"
    run "$PLAN"
    assert_failure
    assert_output --partial 'refused 1'
  done
  grep -q 'brand kit' <<<"$(inbox)" || fail "the line left the Inbox"
}

@test "a size l plan that rewrites the row to s or m, and an m plan with no split, are accepted (ar-7214)" {
  sheet '' '- a brand kit for the studio\n- the menu flickers\n'
  leave 'brand kit'; leave 'menu flickers'
  answers '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "m", "split": []}' \
    '{"row": "fix(ui): the menu flickers", "goal": "no flicker", "approach": ["trace it"], "checks": ["it is still"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  assert_output --partial 'refused 0'
}

@test "a plan with no goal, or no row, is refused, recorded, and not asked for again" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  answer '{"row": "feat(brand): a brand kit", "approach": ["something"]}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  run record
  assert_output --regexp '"action":"refused".*the plan had no goal'
  grep -q 'outcome=FAILED .*why: scratch: the plan had no goal$' "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 0'
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "asked the model again"

  sheet '' '- the menu flickers\n'
  leave 'menu flickers'
  answer '{"row": "#plan #go", "goal": "no flicker", "approach": ["trace it"], "checks": ["it is still"], "size": "s", "split": []}'
  run "$PLAN"
  assert_failure
  run record
  assert_output --regexp '"action":"refused".*the plan named no row'
  grep -q 'menu flickers' <<<"$(inbox)" || fail "the line left the Inbox"
}

@test "a plan the model refuses as needs info is recorded and BLOCKED, not FAILED, and not asked for again (ar-7443)" {
  # 2026-12-02: three rows refused as needs info failed the unit (exit 1), though nothing broke.
  sheet '' '- bot routing\n'
  leave 'bot routing'
  answer '{"goal": "", "checks": [], "refuse": "no fault named"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'refused 1'
  assert_equal "$(cat "$HOME/.local/state/agentctl/inbox-plan/last-outcome")" BLOCKED
  grep -q 'outcome=BLOCKED .*why: scratch: needs info: no fault named$' "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  grep -q 'bot routing' <<<"$(inbox)" || fail "the line left the Inbox"
  run record
  assert_output --regexp '"action":"refused".*needs info: no fault named'
  run "$PLAN"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "asked the model again"
}

@test "a failed model call keeps its stderr in the log and its first words in the outcome" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  printf '#!/usr/bin/env bash\necho "harness: claude exited 1" >&2\nexit 1\n' >"$SANDBOX/bin/model-stub"
  run "$PLAN"
  assert_failure
  assert_output --partial 'harness: claude exited 1'
  grep -q 'outcome=FAILED .*why: scratch (a brand kit for the studio): model call failed: harness: claude exited 1$' \
    "$HOME/.local/state/agentctl/inbox-plan/activity.log"
}

@test "a failed board read names notes' own error in the log and the outcome, and asks no model" {
  sheet '' '- a brand kit for the studio\n'
  leave 'brand kit'
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$*" = "board --json" ] && { echo "error: sheet scratch: bad heading" >&2; exit 2; }\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$PLAN"
  assert_failure
  assert_output --partial 'notes board --json failed (exit 2): error: sheet scratch: bad heading'
  grep -q 'outcome=FAILED .*why: notes board --json failed (exit 2): error: sheet scratch: bad heading$' \
    "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  [ ! -e "$NOTES_FIXTURE/model.log" ]
}

@test "no line left for the planner: no model call, a board #plan row included; --dry-run writes nothing" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n' '- the menu flickers\n'
  run "$PLAN"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model ran with nothing to plan"
  leave 'menu flickers'
  answer '{"row": "fix(ui): the menu flickers", "goal": "no flicker", "approach": [], "checks": ["it is still"], "size": "m", "split": []}'
  before="$(cat "$SHEET")"; rec="$(record)"
  run "$PLAN" --dry-run
  assert_success
  assert_output --partial 'would plan [scratch] - the menu flickers -> --as fix\(ui\):\ the\ menu\ flickers\ #size/m --detail goal:\ no\ flicker'
  [ "$(cat "$SHEET")" = "$before" ] || fail "a dry run wrote the sheet"
  [ "$(record)" = "$rec" ] || fail "a dry run wrote the record"
}

# One exit code per model call, in order; a call past the list exits 0.
rcs() { printf '%s\n' "$@" >"$NOTES_FIXTURE/model.rc"; }
outcome() { cat "$HOME/.local/state/agentctl/inbox-plan/last-outcome"; }

@test "a budget stop ends the pass BLOCKED with exit 75: one call, no refusal, the lines wait" {
  sheet '' '- a brand kit\n- the menu flickers\n'
  leave 'brand kit'; leave 'menu flickers'
  rcs 75
  run "$PLAN"
  assert_failure 75
  assert_output --partial 'stopped at its budget'
  refute_output --partial 'model call failed'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 1
  assert_equal "$(outcome)" BLOCKED
  run tail -n 1 "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  assert_output --regexp 'outcome=BLOCKED budget: .*why: stopped at its budget'
  run record
  refute_output --partial '"action":"refused"'
  assert_equal "$(inbox | wc -l)" 2
}

@test "a line planned before the budget stop stays planned, and the pass is BLOCKED" {
  sheet '' '- a brand kit\n- the menu flickers\n'
  leave 'brand kit'; leave 'menu flickers'
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  rcs 0 75
  run "$PLAN"
  assert_failure 75
  assert_output --partial 'planned 1'
  assert_equal "$(outcome)" BLOCKED
  assert_equal "$(inbox | wc -l)" 1
}

@test "a line that failed before the budget stop keeps the pass FAILED, exit 1" {
  sheet '' '- a brand kit\n- the menu flickers\n'
  leave 'brand kit'; leave 'menu flickers'
  rcs 1 75
  run "$PLAN"
  assert_failure 1
  assert_output --partial 'model call failed'
  assert_equal "$(outcome)" FAILED
}

# The review hold: a stub fleet-dispatch logs each start and keeps its brief; a stub agent-queue
# lists $NOTES_FIXTURE/queue.jsonl as the open items.
hold_stubs() {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$NOTES_FIXTURE/dispatch.log"\nwhile [ $# -gt 0 ]; do [ "$1" = --brief ] && cp "$2" "$NOTES_FIXTURE/brief.md"; shift; done\n[ -z "${DISPATCH_OUT:-}" ] || echo "$DISPATCH_OUT"\nexit "${DISPATCH_RC:-0}"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\n[ "${QUEUE_RC:-0}" = 0 ] || exit "$QUEUE_RC"\n[ "$1" = show ] && { cat "$NOTES_FIXTURE/show.json" 2>/dev/null; exit; }\ncat "$NOTES_FIXTURE/queue.jsonl" 2>/dev/null || true\n' >"$SANDBOX/bin/agent-queue"
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/systemctl.log"\n' >"$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/systemctl"
  answer '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "l", "split": ["docs(brand): the guide #size/m", "feat(brand): the logos #size/s"]}'
}

@test "hold: the person's #plan line is filed planned, unsplit, keeping their #plan, then queued as a plan item for dispatch to start" {
  hold_stubs
  sheet '' '- brand kit for the studio #plan\n'
  leave 'brand kit'
  run "$PLAN"
  assert_success
  id="$(planned_id)"
  assert_output --partial "scratch $id: held for review, its plan item queued"
  assert_output --partial 'planned 1, split into 0 rows, refused 0, held 1 for review'
  run cat "$NOTES_FIXTURE/dispatch.log"
  assert_output --regexp "^start --queue-only --profile personal --project scratch --row $id --brief .* --mode plan$"
  run cat "$NOTES_FIXTURE/brief.md"
  assert_output --partial 'reviews the plan: feat(brand): a brand kit #size/l #plan'
  assert_output --partial 'goal: one kit'
  assert_output --partial 'ExitPlanMode'
  run cat "$SHEET"
  assert_output --regexp "feat\(brand\): a brand kit #size/l #plan .*id:$id "
  refute_output --partial '#of/'
  assert_output --partial '  goal: one kit'
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
}

@test "hold: a #go line and a line a session wrote are planned here, with no session and no #plan (negative control)" {
  hold_stubs
  answers '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}' \
    '{"row": "fix(ui): the menu flickers", "goal": "no flicker", "approach": ["trace it"], "checks": ["it is still"], "size": "s", "split": []}'
  sheet '' '- brand kit for the studio #plan #go\n- the menu flickers #plan #from/ar-1\n'
  leave 'brand kit'; leave 'menu flickers'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  refute_output --partial 'held'
  [ ! -e "$NOTES_FIXTURE/dispatch.log" ] || fail "a line that needs no review was held: $(cat "$NOTES_FIXTURE/dispatch.log")"
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  grep -q '^- \[ \] .*#plan' "$SHEET" && fail "a #plan the person did not hold on reached a row"
  true
}

@test "hold: every held line is planned and held in one pass, however many plan items are open; a dry run starts nothing" {
  hold_stubs
  printf '{"slug": "a%s", "mode": "plan", "tags": "requested"}\n' 1 2 3 4 >"$NOTES_FIXTURE/queue.jsonl"
  sheet '' '- one #plan\n- two #plan\n- three #plan\n- four #plan\n'
  leave '#plan'
  local p k a=()
  for p in one two three four; do a+=("{\"row\": \"feat(brand): the $p kit\", \"goal\": \"$p\", \"approach\": [\"collect\"], \"checks\": [\"renders\"], \"size\": \"s\", \"split\": []}"); done
  answers "${a[@]}" "${a[@]}"
  run "$PLAN" --dry-run
  assert_success
  assert_output --partial 'would plan [scratch] - one #plan ->'
  assert_output --partial 'then hold it for review'
  [ ! -e "$NOTES_FIXTURE/dispatch.log" ] || fail "a dry run started a session"
  rm -f "$NOTES_FIXTURE/model.log"
  run "$PLAN"
  assert_success
  assert_output --partial 'held 4 for review'
  refute_output --partial 'waiting in the Inbox'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 4
  run inbox
  for k in one two three four; do refute_output --partial "$k #plan"; done
}

@test "hold: a start that fails fails the pass, the row keeping #plan" {
  hold_stubs
  sheet '' '- one #plan\n'
  leave '#plan'
  DISPATCH_RC=1 run "$PLAN"
  assert_failure 1
  assert_output --partial ': not held'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 1
  grep -q FAILED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
  grep -q 'feat(brand): a brand kit .*#plan' "$SHEET" || fail "the unheld row lost the person's #plan, so dispatch would one-shot it"
}

@test "hold: --kick starts a pass for a held line, however many plan items are open, and none with no line waiting" {
  hold_stubs
  printf '{"slug": "a%s", "mode": "plan", "tags": "requested"}\n' 1 2 3 4 >"$NOTES_FIXTURE/queue.jsonl"
  sheet '' ''
  run "$PLAN" --kick
  assert_success
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "a kick with nothing to do started the unit"
  sheet '' '- one #plan\n'
  leave '#plan'
  run "$PLAN" --kick
  assert_success
  grep -qx -- '--user start --no-block agentctl@inbox-plan.service' "$NOTES_FIXTURE/systemctl.log" || fail "a held line did not start the unit"
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "a kick asked the model"
}

@test "kick: at its budget no line starts a pass and it pages once; under it, it does" {
  hold_stubs
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/notify.log"\n' >"$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/agent-notify"
  printf 'NAME=inbox-plan\nBUDGET_DAY_USD=5\nMAX_CALLS_HOUR=6\n' >"$AGENTCTL_CONF_DIR/inbox-plan.conf"
  calls="$HOME/.local/state/agentctl/calls.jsonl"
  mkdir -p "$(dirname "$calls")"
  jq -cn --arg at "$(date -Iseconds)" '{agent: "inbox-plan", at: $at, cost_usd: 6}' >"$calls"
  sheet '' '- two\n'
  leave 'two'
  # The caller's own caps (inbox-triage's unit environment) are not inbox-plan's.
  BUDGET_DAY_USD=100 run "$PLAN" --kick
  assert_success
  assert_output --partial 'at its budget, not started: over its daily budget: $6 of $5'
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "a kick at its budget started the unit"
  run "$PLAN" --kick
  [ "$(wc -l <"$NOTES_FIXTURE/notify.log")" = 1 ] || fail "the stop paged more than once a day"
  run cat "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  assert_line --partial 'outcome=BLOCKED budget: over its daily budget: $6 of $5 (BUDGET_DAY_USD) why: at its budget cap'
  [ "${#lines[@]}" = 1 ] || fail "two kicks at one stop wrote ${#lines[@]} outcome lines"
  # A held line costs a call too (its row is planned first), so at the budget it starts nothing either.
  sheet '' '- one #plan\n'
  leave '#plan'
  run "$PLAN" --kick
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "a held line started the unit at its budget"
  jq -cn '{agent: "inbox-plan", at: "2026-01-01T00:00:00-08:00", cost_usd: 6}' >"$calls"
  run "$PLAN" --kick
  grep -q 'agentctl@inbox-plan' "$NOTES_FIXTURE/systemctl.log" || fail "a kick under its budget did not start the unit"
}

@test "hold: a row whose own item already finished ok is a refusal, not a failure: BLOCKED, recorded" {
  hold_stubs
  sheet '' '- one #plan\n'
  leave '#plan'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: row left started for the orphan pass: sc-1 already finished ok (2026-11-12T21:00:23Z, PR o/r#1)'
  run "$PLAN"
  assert_success
  assert_output --partial '(not held: fleet-dispatch: skip scratch'
  assert_output --partial 'refused 1'
  assert_equal "$(outcome)" BLOCKED
  run tail -n 1 "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  assert_output --regexp 'outcome=BLOCKED .*why: scratch: not held: .*already finished ok'
  run record
  assert_output --regexp '"action":"refused".*already finished ok'
  run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 1
}

@test "hold: a row gated on a pending ask stays planned with the person's #plan, for dispatch to start in plan mode" {
  hold_stubs
  sheet '' '- one #plan\n'
  leave '#plan'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: sc-1 waits on ask dWWuvc=retry (pending)'
  run "$PLAN"
  assert_success
  assert_output --partial 'sc-1: not held yet: fleet-dispatch: skip scratch: sc-1 waits on ask'
  assert_output --partial 'refused 0'
  assert_output --partial '1 gated'
  assert_equal "$(outcome)" WORKED
  run record
  refute_output --partial '"action":"refused"'
  grep -q 'feat(brand): a brand kit .*#plan .*id:sc-1' "$SHEET" || fail "the gated row lost the person's #plan"
}

@test "hold: a gated row does not stop the next held line" {
  hold_stubs
  sheet '' '- one #plan\n- two #plan\n'
  leave '#plan'
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$NOTES_FIXTURE/dispatch.log"\ncase "$*" in *"--row sc-1 "*) echo "fleet-dispatch: skip scratch: sc-1 waits on ask x=retry (pending)"; exit 1 ;; esac\n' >"$SANDBOX/bin/fleet-dispatch"
  answers '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}' \
    '{"row": "feat(brand): the logo set", "goal": "the logos", "approach": ["draw"], "checks": ["they render"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'held for review, its plan item queued'
  assert_output --partial 'held 1 for review, 1 gated'
  assert_equal "$(outcome)" WORKED
}

@test "hold: a gate that never clears is still a failure (negative control)" {
  hold_stubs
  sheet '' '- one #plan\n'
  leave '#plan'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: sc-1 gate #after/x never clears: PR closed'
  run "$PLAN"
  assert_failure
  assert_equal "$(outcome)" FAILED
}

@test "hold: a refused hold and a budget stop in one pass end BLOCKED with exit 75, not FAILED" {
  hold_stubs
  sheet '' '- one #plan\n- the menu flickers\n'
  leave '#plan'; leave 'menu flickers'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: row un-started, recorded failed: sc-1 already finished ok (x)'
  rcs 0 75
  run "$PLAN"
  assert_failure 75
  assert_equal "$(outcome)" BLOCKED
}

@test "hold: a refused hold beside a planned line still ends BLOCKED, with the refusal in the outcome" {
  hold_stubs
  sheet '' '- one #plan\n- the menu flickers\n'
  leave '#plan'; leave 'menu flickers'
  answers '{"row": "feat(brand): a brand kit", "goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}' \
    '{"row": "fix(ui): the menu flickers", "goal": "no flicker", "approach": ["trace it"], "checks": ["it is still"], "size": "s", "split": []}'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: row left started for the orphan pass: sc-1 already finished ok (x)'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  assert_equal "$(outcome)" BLOCKED
  run tail -n 1 "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  assert_output --regexp 'outcome=BLOCKED .*why: scratch: not held: .*already finished ok'
}

# --backfill (notes-cli docs/board.md, "The brief"): the feed's unbriefed agent rows get only their missing brief keys.
@test "--backfill briefs only the unbriefed agent rows, writes only the missing keys, and keeps the words" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}'
  agent_sheet '- [ ] fix(ui): the menu flickers #low <!-- id:sc-1 -->\n- [ ] fix(ui): half a brief #low <!-- id:sc-2 -->\n  goal: the menu stays put\n  ctx: MenuStack.push\n- [ ] fix(ui): briefed #low <!-- id:sc-3 -->\n  goal: g\n  check: c\n- [ ] epic(ui): the ui pass <!-- id:sc-4 -->\n- [ ] feat(ui): a #plan row #low #plan <!-- id:sc-5 -->\n'
  answer '{"goal": "the menu draws once a frame", "checks": ["one", "two", "three", "four"], "ctx": ["MenuView.redraw"], "out": ["no new menu"], "approach": [], "size": "l", "split": ["fix(ui): never written #size/s"], "epic": "sc-4", "refuse": ""}'
  run "$PLAN" --backfill
  assert_success
  assert_output --partial 'briefed 2, refused 0'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  grep -q 'write the brief for one open task' "$NOTES_FIXTURE/args.txt" || fail "the backfill prompt never reached the model"
  ! grep -q 'Open rows on this board' "$NOTES_FIXTURE/args.txt" || fail "a backfill prompt carried the board's rows"
  run awk '/id:sc-1 -->/ { f = 1; print; next } /^- \[/ { f = 0 } f' "$SHEET"
  assert_output --regexp '^- \[ \] fix\(ui\): the menu flickers #low #owner/agent <!--'
  refute_output --partial '#size/'
  refute_output --partial '#of/'
  assert_output --partial '  goal: the menu draws once a frame'
  assert_output --partial '  check: three'
  refute_output --partial '  check: four'
  assert_output --partial '  ctx: MenuView.redraw'
  assert_output --partial '  out: no new menu'
  assert_output --partial "  src: inbox-plan $(date +%m%d)"
  # sc-2 had a goal: it gains checks and keeps its one goal.
  run awk '/id:sc-2 -->/ { f = 1; next } /^- \[/ { f = 0 } f' "$SHEET"
  assert_output --partial '  goal: the menu stays put'
  refute_output --partial 'once a frame'
  assert_output --partial '  check: one'
  # ... and its own ctx, never a second.
  assert_output --partial '  ctx: MenuStack.push'
  refute_output --partial 'MenuView.redraw'
  run grep -c 'never written' "$SHEET"
  assert_output 0
  run record
  assert_output --regexp '"action":"planned".*"id":"sc-1".*backfill: '
  # A hand backfill writes no outcome for the runner.
  log="$HOME/.local/state/agentctl/inbox-plan/activity.log"
  [ ! -e "$log" ] || ! grep -q 'outcome=' "$log" || fail "a backfill reported the runner's outcome"
}

@test "--backfill also briefs a row aimed at a later release, which doctor counts and the feed holds in later" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}'
  agent_sheet '- [ ] fix(ui): aimed later #low #v0.2.0 <!-- id:sc-1 -->\n'
  notes board --json | jq -e '[.rows[] | select(.id == "sc-1")] | length == 0' >/dev/null || fail "sc-1 is in the open version's rows"
  answer '{"goal": "the menu draws once a frame", "checks": ["one"]}'
  run "$PLAN" --backfill
  assert_success
  assert_output --partial 'briefed 1, refused 0'
  run awk '/id:sc-1 -->/ { f = 1; next } /^- \[/ { f = 0 } f' "$SHEET"
  assert_output --partial '  goal: the menu draws once a frame'
  assert_output --partial '  check: one'
}

@test "--backfill: a row the model cannot brief is refused as needs info and not asked again" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}'
  agent_sheet '- [ ] fix(ui): the thing #low <!-- id:sc-1 -->\n'
  before="$(cat "$SHEET")"
  answer '{"goal": "", "checks": [], "refuse": "which thing is broken"}'
  run "$PLAN" --backfill
  # A refusal is a row to drop or ask about, not a failed pass.
  assert_success
  assert_output --partial 'briefed 0, refused 1'
  [ "$(cat "$SHEET")" = "$before" ] || fail "a refused row was written"
  run record
  assert_output --regexp '"action":"refused".*needs info: which thing is broken'
  run "$PLAN" --backfill
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 1
  # A row given more detail lines is asked again.
  agent_sheet '- [ ] fix(ui): the thing #low <!-- id:sc-1 -->\n  ctx: the login menu\n'
  run "$PLAN" --backfill
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  # A brief with no check is refused too: a goal alone is half a brief.
  agent_sheet '- [ ] fix(ui): another thing #low <!-- id:sc-2 -->\n'
  answer '{"goal": "it is fixed", "checks": []}'
  run "$PLAN" --backfill
  assert_success
  run record
  assert_output --partial 'the plan had no check'
}

@test "--backfill --max caps the calls, --dry-run writes nothing, and --max alone or with --kick is refused" {
  agent_sheet '- [ ] fix(ui): one #low <!-- id:sc-1 -->\n- [ ] fix(ui): two #low <!-- id:sc-2 -->\n- [ ] fix(ui): three #low <!-- id:sc-3 -->\n'
  answer '{"goal": "g", "checks": ["c"]}'
  before="$(cat "$SHEET")"
  run "$PLAN" --backfill --max 2 --dry-run
  assert_success
  assert_output --partial 'would brief [scratch] sc-1:'
  assert_output --partial 'would brief [scratch] sc-2:'
  refute_output --partial 'sc-3'
  assert_output --partial 'would brief 2, refused 0'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  [ "$(cat "$SHEET")" = "$before" ] || fail "a dry run wrote the sheet"
  [ -z "$(record)" ] || fail "a dry run wrote the record"
  run "$PLAN" --max 2
  assert_failure 2
  run "$PLAN" --backfill --kick
  assert_failure 2
  run "$PLAN" --backfill --max two
  assert_failure 2
  run "$PLAN" --backfill --max
  assert_failure 2
  run "$PLAN" --backfill --project
  assert_failure 2
}
