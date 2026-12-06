#!/usr/bin/env bats
# agentctl-inbox-plan: a #plan row gets its plan as detail lines and loses the tag, through
# `notes ptask --exact edit` and `ptask add` only.
#
# The real notes against a sandbox vault, as tests/integ/inbox_triage/*.bats: the CI rust job builds notes
# and sets NOTES_BIN; without it every case skips.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"   # the real notes runs `agent-hold check intake` by name, on the sandbox HOME
  PLAN="$REPO_ROOT/.local/bin/agentctl-inbox-plan"
  PROJ="$HOME/.notes/lab/projects/current"
  SHEET="$PROJ/scratch/README.md"
  mkdir -p "$PROJ/scratch" "$HOME/.config/notes" "$SANDBOX/code/scratch"
  : >"$PROJ/scratch/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  printf '{"paths": {"%s": "scratch"}, "trackers": {"scratch": {"code": "sc"}}}\n' "$SANDBOX/code/scratch" >"$PROJECT_MAP_FILE"
  export INBOX_PLAN_CMD=model-stub
  printf '#!/usr/bin/env bash\necho called >> "$NOTES_FIXTURE/model.log"\nfor a; do case "$a" in *"The row:"*) echo "the prompt came as an argument" >\&2; exit 64 ;; esac; done\n{ printf "%%s\\n" "$@"; cat; } > "$NOTES_FIXTURE/args.txt"\ncat "$NOTES_FIXTURE/model.out" 2>/dev/null\nrc="$(sed -n "$(wc -l <"$NOTES_FIXTURE/model.log")p" "$NOTES_FIXTURE/model.rc" 2>/dev/null)"\nexit "${rc:-0}"\n' >"$SANDBOX/bin/model-stub"
  chmod +x "$SANDBOX/bin/model-stub"
}

sheet() { printf '# scratch\n\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n%b\n' "$1" >"$SHEET"; }
answer() { { echo INBOX-PLAN-START; echo "$1"; echo INBOX-PLAN-END; } >"$NOTES_FIXTURE/model.out"; }
record() { cat "$HOME/.local/state/notes/ingest.jsonl" 2>/dev/null; }

@test "a board whose open rows pass 128 KiB is still planned: the prompt goes on stdin" {
  # 2026-11-12: ask-sweep's call outgrew one argument (E2BIG, exit 126) on agent-runtime's 780 rows.
  rows="$(for i in $(seq 1 3000); do printf -- '- [ ] fix(ui): row %s %s <!-- id:sc-%s -->\\n' "$i" "$(printf 'x%.0s' $(seq 1 90))" "$((i + 10))"; done)"
  sheet "- [ ] feat(brand): a brand kit #size/s #plan <!-- id:sc-1 -->\\n$rows"
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  [ "$(wc -c < "$NOTES_FIXTURE/args.txt")" -gt 131072 ] || fail "the fixture never passed the argument cap"
}

@test "a #plan row gets goal, approach, checks and its split rows, and loses the tag" {
  sheet '- [ ] feat(brand): a brand kit #size/s #plan #high <!-- id:sc-1 -->\n  was: brand kit for the studio\n- [ ] fix(ui): the menu flickers #low <!-- id:sc-2 -->\n'
  answer '{"goal": "one kit with logo, colors and type", "approach": ["collect the assets", "write the guide"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m", "feat(brand): the logo set #size/s"]}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1, split into 2 rows, refused 0'
  grep -qF "type one of $("$NOTES_BIN" row types)," "$NOTES_FIXTURE/args.txt" || fail "the row types never reached the model"
  run cat "$SHEET"
  assert_output --regexp '- \[ \] feat\(brand\): a brand kit .*#size/l .*id:sc-1'
  refute_output --partial '#plan'
  assert_output --partial '  was: brand kit for the studio'
  assert_output --partial '  goal: one kit with logo, colors and type'
  assert_output --partial '  approach: collect the assets'
  assert_output --partial '  check: the guide renders'
  assert_output --partial '  split: 2 rows under sc-1'
  assert_output --regexp 'docs\(brand\): the brand guide #size/m .*#of/sc-1'
  refute_output --partial 'part of sc-1'
  grep -q 'The row: feat(brand): a brand kit #size/s #plan' "$NOTES_FIXTURE/args.txt" || fail "the row never reached the model"
  grep -q 'was: brand kit for the studio' "$NOTES_FIXTURE/args.txt" || fail "its details never reached the model"
  grep -q 'sc-2	fix(ui): the menu flickers' "$NOTES_FIXTURE/args.txt" || fail "the open rows never reached the model"
  grep -qx -- '--add-dir' "$NOTES_FIXTURE/args.txt" || fail "the code was not offered"
  grep -qx "$SANDBOX/code/scratch" "$NOTES_FIXTURE/args.txt"
  run record
  assert_output --regexp '"action":"planned".*"id":"sc-1"'
  assert_output --partial 'split into 2 rows'
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
}

# agent_sheet <task lines>: scratch's agent board, the lane the daily cap counts.
agent_sheet() { mkdir -p "$PROJ/scratch/agent"; printf '# scratch agent board\n\n## Inbox\n\n## Tasks\n%b' "$1" >"$PROJ/scratch/agent/README.md"; }

@test "the daily cap: a split row the board refuses stays on the plan as a held line, and split: counts only the rows added (ar-6670)" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}' # the runner's own rows, not a person's
  settings set intake.daily_cap 1 >/dev/null
  agent_sheet '- [ ] feat(brand): a brand kit #size/s #plan #high <!-- id:sc-1 -->\n'
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m", "feat(brand): the logo set #size/s"]}'
  # The cap holds an unattended writer only; the runner is an intake runner by its unit, so its rows file.
  AGENTCTL_NAME=inbox-plan run "$PLAN"
  assert_success
  assert_output --partial "split row held by the board's daily cap: feat(brand): the logo set #size/s"
  assert_output --partial 'planned 1, split into 1 rows, refused 0'
  run cat "$PROJ/scratch/agent/README.md"
  assert_output --regexp 'docs\(brand\): the brand guide #size/m .*#of/sc-1'
  assert_output --partial '  split: 1 rows under sc-1'
  assert_output --partial '  held split: feat(brand): the logo set #size/s'
  refute_output --partial 'split: 2 rows'
  refute_output --regexp '^- \[ \] feat\(brand\): the logo set'
  # The lines sit under sc-1 itself, not under the child whose text names #of/sc-1.
  run awk '/id:sc-1 -->/ { f = 1; next } /^- \[/ { f = 0 } f' "$PROJ/scratch/agent/README.md"
  assert_output --partial '  split: 1 rows under sc-1'
  assert_output --partial '  held split: feat(brand): the logo set #size/s'
  run record
  assert_output --partial '1 held by the daily cap'
}

@test "a plan puts its row under an open epic it names, and an epic it invents costs only the tag" {
  sheet '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [ ] fix(audio): the gun sound #size/s #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "the gun plays on time", "approach": ["trace it"], "checks": ["it plays"], "size": "s", "split": [], "epic": "sc-9"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  assert_output --regexp 'fix\(audio\): the gun sound .*#of/sc-9 .*id:sc-1'
  grep -q 'sc-9	scratch	epic(audio): the sound pass' "$NOTES_FIXTURE/args.txt" || fail "the epics never reached the model"
  grep -q 'research design market legal' "$NOTES_FIXTURE/args.txt" || fail "the split types are stale"

  sheet '- [ ] fix(audio): the gun sound #size/s #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "the gun plays on time", "approach": ["trace it"], "checks": ["it plays"], "size": "s", "split": [], "epic": "sc-404"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  refute_output --partial '#of/'
  assert_output --partial '  goal: the gun plays on time'
}

@test "a plan moves a row off its standing epic onto the feature epic it names, through tag, and refuses nothing" {
  # 2026-11-23: the planner typed its epic into --text on rows that already had a parent, and the
  # #3267 guard refused all 31 of them in a day.
  sheet '- [ ] epic(ui): ui to standard <!-- id:sc-5 -->\n- [ ] epic(ui): the pause menu #size/l <!-- id:sc-9 -->\n- [ ] fix(ui): the menu lags #size/s #plan #of/sc-5 <!-- id:sc-1 -->\n'
  answer '{"goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": [], "epic": "sc-9"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  assert_output --partial 'refused 0'
  run cat "$SHEET"
  assert_output --regexp 'fix\(ui\): the menu lags .*#of/sc-9 .*id:sc-1'
  refute_line --regexp 'menu lags .*#of/sc-5'
  assert_output --partial '  goal: the menu opens at once'
}

@test "negative control: a row under a chosen parent (a split's row, no epic) keeps it, and says so" {
  sheet '- [ ] epic(ui): the pause menu #size/l <!-- id:sc-9 -->\n- [ ] feat(ui): a pause menu #size/l <!-- id:sc-2 -->\n- [ ] fix(ui): the menu lags #size/s #plan #of/sc-2 <!-- id:sc-1 -->\n'
  answer '{"goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": [], "epic": "sc-9"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  assert_output --partial 'sc-1: stays under sc-2, not the plan'
  run cat "$SHEET"
  assert_output --regexp 'fix\(ui\): the menu lags .*#of/sc-2 .*id:sc-1'
  refute_output --partial '#of/sc-9'
}

@test "a refusal for an #of/ in --text holds no row: the row is planned again" {
  sheet '- [ ] epic(ui): ui to standard <!-- id:sc-5 -->\n- [ ] fix(ui): the menu lags #size/s #plan #of/sc-5 <!-- id:sc-1 -->\n'
  text="$(notes board --json | jq -r '.rows[] | select(.id == "sc-1") | .text')"
  [ -n "$text" ] || fail "the board never listed sc-1"
  notes ingest record --action refused --from scratch \
    --why 'Error: the row is under #of/sc-5, and edit keeps its parent: #of/sc-9 in --text would be dropped.' -- "$text"
  answer '{"goal": "the menu opens at once", "approach": ["profile it"], "checks": ["it opens"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  run cat "$SHEET"
  refute_output --partial '#plan'
}

@test "a row already under an epic keeps it when the plan names another" {
  # 2026-11-23: edit began refusing a --text naming another parent (nc-108), and every such row
  # failed the pass; the board's text carries no #of/, so the old guard never saw the parent.
  sheet '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [ ] epic(ui): the menus #size/l <!-- id:sc-8 -->\n- [ ] fix(audio): the gun sound #size/s #of/sc-9 #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "the gun plays on time", "approach": ["trace it"], "checks": ["it plays"], "size": "s", "split": [], "epic": "sc-8"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1, split into 0 rows, refused 0'
  run cat "$SHEET"
  assert_output --regexp 'fix\(audio\): the gun sound .*#of/sc-9 .*id:sc-1'
  refute_output --partial '#of/sc-8'
  assert_output --partial '  goal: the gun plays on time'
}

@test "a notes with no row types asks no model and leaves the row as it was" {
  sheet '- [ ] feat(brand): a brand kit #size/s #plan #high <!-- id:sc-1 -->\n'
  answer '{"goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  # Replace the link, never write through it: it points at the built binary.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$1" = row ] && exit 2\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$PLAN"
  assert_output --partial 'notes row types failed'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model was asked with no type list"
  grep -q '#plan' "$SHEET" || fail "the row lost its #plan"
}

@test "a size l plan with no split is refused to the person, keeps #plan and is not asked for again (ar-7214)" {
  sheet '- [ ] feat(brand): a brand kit #size/l #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": []}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'planned 0'
  assert_output --partial 'refused 1'
  run cat "$SHEET"
  assert_output --partial '#plan'
  refute_output --partial '  goal:'
  run record
  assert_output --regexp '"action":"refused".*size l with no split'
  run "$PLAN"
  assert_output --partial 'planned 0'
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "the refused row was planned again"
}

@test "a size l plan whose split holds an l row, or one row only, is refused and adds no child (ar-7214)" {
  sheet '- [ ] feat(brand): a brand kit #size/l #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m", "feat(brand): the logo set #size/L"]}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  run record
  assert_output --regexp '"action":"refused".*split has a size l row'
  run cat "$SHEET"
  assert_output --partial '#plan'
  refute_output --partial '#of/sc-1'

  : >"$HOME/.local/state/notes/ingest.jsonl"
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the brand guide #size/m"]}'
  run "$PLAN"
  assert_failure
  run record
  assert_output --regexp '"action":"refused".*size l with no split of 2 to 6'
  run cat "$SHEET"
  refute_output --partial '#of/sc-1'
}

@test "a plan that names no size, or an L plan with only blank split rows, is refused, not planned unsplit (ar-7214)" {
  sheet '- [ ] feat(brand): a brand kit #size/l #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "split": []}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  : >"$HOME/.local/state/notes/ingest.jsonl"
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "L", "split": ["", "  "]}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  : >"$HOME/.local/state/notes/ingest.jsonl"
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "l", "split": ["docs(brand): the guide #size/m", "feat(brand): the logos #size/l, #high"]}'
  run "$PLAN"
  assert_failure
  run record
  assert_output --partial 'split has a size l row'
  run cat "$SHEET"
  refute_output --partial '#of/sc-1'
}

@test "a size l plan that rewrites the row to s or m, and an m plan with no split, are accepted (ar-7214)" {
  sheet '- [ ] feat(brand): a brand kit #size/l #plan <!-- id:sc-1 -->\n- [ ] fix(ui): the menu flickers #size/m #plan <!-- id:sc-2 -->\n'
  answer '{"goal": "one kit", "approach": ["collect the assets"], "checks": ["the guide renders"], "size": "m", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  assert_output --partial 'refused 0'
}

@test "a plan with no goal is refused, recorded, and not asked for again" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n'
  answer '{"approach": ["something"]}'
  run "$PLAN"
  assert_failure
  assert_output --partial 'refused 1'
  run cat "$SHEET"
  assert_output --partial '#plan'
  run record
  assert_output --regexp '"action":"refused".*the plan had no goal'
  grep -q 'outcome=FAILED .*why: scratch: the plan had no goal$' "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 0'
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "asked the model again"
}

@test "a plan the model refuses as needs info is recorded and BLOCKED, not FAILED, and not asked for again (ar-7443)" {
  # 2026-12-02: three rows refused as needs info failed the unit (exit 1), though nothing broke.
  sheet '- [ ] fix(gameplay): bot routing #size/m #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "", "checks": [], "refuse": "no fault named"}'
  run "$PLAN"
  assert_success
  assert_output --partial 'refused 1'
  assert_equal "$(cat "$HOME/.local/state/agentctl/inbox-plan/last-outcome")" BLOCKED
  grep -q 'outcome=BLOCKED .*why: scratch: needs info: no fault named$' "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  run cat "$SHEET"
  assert_output --partial '#plan'
  run record
  assert_output --regexp '"action":"refused".*needs info: no fault named'
  run "$PLAN"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "asked the model again"
}

@test "a failed model call keeps its stderr in the log and its first words in the outcome" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n'
  printf '#!/usr/bin/env bash\necho "harness: claude exited 1" >&2\nexit 1\n' >"$SANDBOX/bin/model-stub"
  run "$PLAN"
  assert_failure
  assert_output --partial 'harness: claude exited 1'
  grep -q 'outcome=FAILED .*why: scratch sc-1: model call failed: harness: claude exited 1$' \
    "$HOME/.local/state/agentctl/inbox-plan/activity.log"
}

@test "a failed board read names notes' own error in the log and the outcome, and asks no model" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n'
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

@test "no #plan row: no model call; --dry-run writes nothing" {
  sheet '- [ ] fix(ui): the menu flickers #low <!-- id:sc-2 -->\n'
  run "$PLAN"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model ran with nothing to plan"
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n'
  answer '{"goal": "a kit", "approach": [], "checks": ["the kit renders"], "size": "m", "split": []}'
  before="$(cat "$SHEET")"
  run "$PLAN" --dry-run
  assert_success
  assert_output --partial 'would plan [scratch] sc-1 -> feat(brand): a brand kit:'
  assert_output --partial 'then tag --add size/m'
  [ "$(cat "$SHEET")" = "$before" ] || fail "a dry run wrote the sheet"
  [ -z "$(record)" ] || fail "a dry run wrote the record"
}

# One exit code per model call, in order; a call past the list exits 0.
rcs() { printf '%s\n' "$@" >"$NOTES_FIXTURE/model.rc"; }
outcome() { cat "$HOME/.local/state/agentctl/inbox-plan/last-outcome"; }

@test "a budget stop ends the pass BLOCKED with exit 75: one call, no refusal, the rows wait" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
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
  assert_equal "$(grep -c '#plan' "$SHEET")" 2
}

@test "a row planned before the budget stop stays planned, and the pass is BLOCKED" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
  answer '{"goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  rcs 0 75
  run "$PLAN"
  assert_failure 75
  assert_output --partial 'planned 1'
  assert_equal "$(outcome)" BLOCKED
  assert_equal "$(grep -c '#plan' "$SHEET")" 1
}

@test "a row that failed before the budget stop keeps the pass FAILED, exit 1" {
  sheet '- [ ] feat(brand): a brand kit #plan <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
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
}

@test "hold: a requested #plan row opens a plan-mode session for review, and no model plans it" {
  hold_stubs
  sheet '- [ ] feat(brand): a brand kit #plan #requested <!-- id:sc-1 -->\n  was: brand kit for the studio\n'
  run "$PLAN"
  assert_success
  assert_output --partial 'sc-1: held in a plan session for review'
  assert_output --partial 'held 1 for review, 0 waiting (cap 3)'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model planned a row the person reviews"
  run cat "$NOTES_FIXTURE/dispatch.log"
  assert_output --regexp '^start --profile personal --project scratch --row sc-1 --brief .* --mode plan$'
  run cat "$NOTES_FIXTURE/brief.md"
  assert_output --partial 'reviews the plan: feat(brand): a brand kit #plan #requested'
  assert_output --partial 'was: brand kit for the studio'
  assert_output --partial 'ExitPlanMode'
  grep -q '#plan' "$SHEET" || fail "the hold edited the row"
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
}

@test "hold: a #go row and a row nobody asked for are planned here, with no session (negative control)" {
  hold_stubs
  sheet '- [ ] feat(brand): a brand kit #plan #requested #go <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
  answer '{"goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 2'
  refute_output --partial 'held'
  [ ! -e "$NOTES_FIXTURE/dispatch.log" ] || fail "a row that needs no review was held: $(cat "$NOTES_FIXTURE/dispatch.log")"
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
}

@test "hold: past the cap of open plan items the row keeps #plan; a dry run starts nothing" {
  hold_stubs
  printf '%s\n' '{"slug": "a", "mode": "plan", "tags": "requested"}' '{"slug": "b", "mode": "plan", "tags": "#area/ci"}' \
    '{"slug": "c", "mode": "oneshot", "tags": "requested"}' >"$NOTES_FIXTURE/queue.jsonl"
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] feat(b): two #plan #requested <!-- id:sc-2 -->\n- [ ] feat(c): three #plan #requested <!-- id:sc-3 -->\n'
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 2
  run "$PLAN" --dry-run
  assert_success
  assert_output --partial 'would hold [scratch] sc-1 in a plan session'
  [ ! -e "$NOTES_FIXTURE/dispatch.log" ] || fail "a dry run started a session"
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 2
  run "$PLAN"
  assert_success
  assert_output --partial 'held 1 for review, 2 waiting (cap 2)'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 1
  grep -q -- '--row sc-1 ' "$NOTES_FIXTURE/dispatch.log" || fail "not the oldest row: $(cat "$NOTES_FIXTURE/dispatch.log")"
  assert_equal "$(grep -c '#plan' "$SHEET")" 3
}

@test "hold: a queue it cannot read, or a start that fails, holds nothing and fails the pass once" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] feat(b): two #plan #requested <!-- id:sc-2 -->\n'
  QUEUE_RC=1 run "$PLAN"
  assert_failure 1
  assert_output --partial 'agent-queue list failed'
  assert_output --partial '2 waiting (queue unread)'
  [ ! -e "$NOTES_FIXTURE/dispatch.log" ] || fail "a blind cap started a session"
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 1
  DISPATCH_RC=1 run "$PLAN"
  assert_failure 1
  assert_output --partial 'sc-1: not held'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 1
  grep -q FAILED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
}

@test "hold: a row promoted but not started is held as its queued plan item, and the pass works" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n'
  echo '{"slug": "sc-1", "state": "queued", "mode": "plan"}' >"$NOTES_FIXTURE/show.json"
  DISPATCH_RC=1 run "$PLAN"
  assert_success
  assert_output --partial 'sc-1: held as a queued plan item'
  assert_output --partial 'held 1 for review'
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-plan/last-outcome"
}

@test "hold: --kick starts no pass when the only rows waiting are held past the cap, and does with a slot" {
  hold_stubs
  echo '{"slug": "a", "mode": "plan", "tags": "requested"}' >"$NOTES_FIXTURE/queue.jsonl"
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n'
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 1
  run "$PLAN" --kick
  assert_success
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "a kick with nothing to do started the unit"
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 2
  run "$PLAN" --kick
  assert_success
  grep -qx -- '--user start --no-block agentctl@inbox-plan.service' "$NOTES_FIXTURE/systemctl.log" || fail "a free slot did not start the unit"
  rm "$NOTES_FIXTURE/systemctl.log"
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] fix(b): two #plan <!-- id:sc-2 -->\n'
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 1
  run "$PLAN" --kick
  grep -q 'agentctl@inbox-plan' "$NOTES_FIXTURE/systemctl.log" || fail "a row to plan did not start the unit"
}

@test "kick: at its budget a row to plan starts no pass and pages once; under it, or with a held row's slot, it does" {
  hold_stubs
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/notify.log"\n' >"$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/agent-notify"
  printf 'NAME=inbox-plan\nBUDGET_DAY_USD=5\nMAX_CALLS_HOUR=6\nINBOX_PLAN_MAX=3\nINBOX_PLAN_REVIEW_MAX=3\n' >"$AGENTCTL_CONF_DIR/inbox-plan.conf"
  calls="$HOME/.local/state/agentctl/calls.jsonl"
  mkdir -p "$(dirname "$calls")"
  jq -cn --arg at "$(date -Iseconds)" '{agent: "inbox-plan", at: $at, cost_usd: 6}' >"$calls"
  sheet '- [ ] fix(b): two #plan <!-- id:sc-2 -->\n'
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
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] fix(b): two #plan <!-- id:sc-2 -->\n'
  run "$PLAN" --kick
  grep -q 'agentctl@inbox-plan' "$NOTES_FIXTURE/systemctl.log" || fail "a held row with a slot did not start the unit"
  rm "$NOTES_FIXTURE/systemctl.log"
  sheet '- [ ] fix(b): two #plan <!-- id:sc-2 -->\n'
  jq -cn '{agent: "inbox-plan", at: "2026-01-01T00:00:00-08:00", cost_usd: 6}' >"$calls"
  run "$PLAN" --kick
  grep -q 'agentctl@inbox-plan' "$NOTES_FIXTURE/systemctl.log" || fail "a kick under its budget did not start the unit"
}

@test "hold: a row whose own item already finished ok is a refusal, not a failure: BLOCKED, recorded, not tried again" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n'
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

@test "hold: a row gated on a pending ask is not ready yet: NOOP, not recorded, tried again next pass" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: sc-1 waits on ask dWWuvc=retry (pending)'
  run "$PLAN"
  assert_success
  assert_output --partial 'sc-1: not held yet: fleet-dispatch: skip scratch: sc-1 waits on ask'
  assert_output --partial 'refused 0'
  assert_output --partial '1 gated'
  assert_equal "$(outcome)" NOOP
  run record
  refute_output --partial '"action":"refused"'
  run "$PLAN"
  assert_success
  assert_equal "$(wc -l <"$NOTES_FIXTURE/dispatch.log")" 2
}

@test "hold: a gated row gives its slot to the next held row" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] feat(b): two #plan #requested <!-- id:sc-2 -->\n'
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$NOTES_FIXTURE/dispatch.log"\ncase "$*" in *"--row sc-1 "*) echo "fleet-dispatch: skip scratch: sc-1 waits on ask x=retry (pending)"; exit 1 ;; esac\n' >"$SANDBOX/bin/fleet-dispatch"
  agent_conf_set inbox-plan INBOX_PLAN_REVIEW_MAX 1
  run "$PLAN"
  assert_success
  assert_output --partial 'sc-2: held in a plan session for review'
  assert_output --partial 'held 1 for review, 0 waiting (cap 1), 1 gated'
  assert_equal "$(outcome)" WORKED
}

@test "hold: a gate that never clears is still a failure (negative control)" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: sc-1 gate #after/x never clears: PR closed'
  run "$PLAN"
  assert_failure
  assert_equal "$(outcome)" FAILED
  export DISPATCH_OUT='fleet-dispatch: skip scratch: sc-1 waits on ask y=retry (pending); gate #after/x never clears: PR closed'
  run "$PLAN"
  assert_failure
  assert_equal "$(outcome)" FAILED
}

@test "hold: a refused hold and a budget stop in one pass end BLOCKED with exit 75, not FAILED" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: row un-started, recorded failed: sc-1 already finished ok (x)'
  rcs 75
  run "$PLAN"
  assert_failure 75
  assert_equal "$(outcome)" BLOCKED
}

@test "hold: a refused hold beside a planned row still ends BLOCKED, with the refusal in the outcome" {
  hold_stubs
  sheet '- [ ] feat(a): one #plan #requested <!-- id:sc-1 -->\n- [ ] fix(ui): the menu #plan <!-- id:sc-2 -->\n'
  answer '{"goal": "one kit", "approach": ["collect"], "checks": ["renders"], "size": "s", "split": []}'
  export DISPATCH_RC=1 DISPATCH_OUT='fleet-dispatch: skip scratch: row left started for the orphan pass: sc-1 already finished ok (x)'
  run "$PLAN"
  assert_success
  assert_output --partial 'planned 1'
  assert_equal "$(outcome)" BLOCKED
  run tail -n 1 "$HOME/.local/state/agentctl/inbox-plan/activity.log"
  assert_output --regexp 'outcome=BLOCKED .*why: scratch: not held: .*already finished ok'
}

# --backfill (README "The brief"): the feed's unbriefed agent rows get only their missing brief keys.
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
  run awk '/id:sc-1 -->/ { f = 1; print; next } /^- \[/ { f = 0 } f' "$PROJ/scratch/agent/README.md"
  assert_output --regexp '^- \[ \] fix\(ui\): the menu flickers #low <!--'
  refute_output --partial '#size/'
  refute_output --partial '#of/'
  assert_output --partial '  goal: the menu draws once a frame'
  assert_output --partial '  check: three'
  refute_output --partial '  check: four'
  assert_output --partial '  ctx: MenuView.redraw'
  assert_output --partial '  out: no new menu'
  assert_output --partial "  src: inbox-plan $(date +%m%d)"
  # sc-2 had a goal: it gains checks and keeps its one goal.
  run awk '/id:sc-2 -->/ { f = 1; next } /^- \[/ { f = 0 } f' "$PROJ/scratch/agent/README.md"
  assert_output --partial '  goal: the menu stays put'
  refute_output --partial 'once a frame'
  assert_output --partial '  check: one'
  # ... and its own ctx, never a second.
  assert_output --partial '  ctx: MenuStack.push'
  refute_output --partial 'MenuView.redraw'
  run grep -c 'never written' "$PROJ/scratch/agent/README.md"
  assert_output 0
  run record
  assert_output --regexp '"action":"planned".*"id":"sc-1".*backfill: '
  # A hand backfill writes no outcome for the runner.
  log="$HOME/.local/state/agentctl/inbox-plan/activity.log"
  [ ! -e "$log" ] || ! grep -q 'outcome=' "$log" || fail "a backfill reported the runner's outcome"
}

@test "--backfill also briefs a row aimed at a later release, which doctor counts and the feed holds in later" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}'
  mkdir -p "$PROJ/scratch/agent"
  printf '# scratch agent board\nVersion: v0.1.0\n\n## Inbox\n\n## Tasks\n- [ ] fix(ui): aimed later #low #v0.2.0 <!-- id:sc-1 -->\n' >"$PROJ/scratch/agent/README.md"
  notes board --json | jq -e '[.rows[] | select(.id == "sc-1")] | length == 0' >/dev/null || fail "sc-1 is in the open version's rows"
  answer '{"goal": "the menu draws once a frame", "checks": ["one"]}'
  run "$PLAN" --backfill
  assert_success
  assert_output --partial 'briefed 1, refused 0'
  run awk '/id:sc-1 -->/ { f = 1; next } /^- \[/ { f = 0 } f' "$PROJ/scratch/agent/README.md"
  assert_output --partial '  goal: the menu draws once a frame'
  assert_output --partial '  check: one'
}

@test "--backfill: a row the model cannot brief is refused as needs info and not asked again" {
  export AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-plan.service"}'
  agent_sheet '- [ ] fix(ui): the thing #low <!-- id:sc-1 -->\n'
  before="$(cat "$PROJ/scratch/agent/README.md")"
  answer '{"goal": "", "checks": [], "refuse": "which thing is broken"}'
  run "$PLAN" --backfill
  # A refusal is a row to drop or ask about, not a failed pass.
  assert_success
  assert_output --partial 'briefed 0, refused 1'
  [ "$(cat "$PROJ/scratch/agent/README.md")" = "$before" ] || fail "a refused row was written"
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
  before="$(cat "$PROJ/scratch/agent/README.md")"
  run "$PLAN" --backfill --max 2 --dry-run
  assert_success
  assert_output --partial 'would brief [scratch] sc-1:'
  assert_output --partial 'would brief [scratch] sc-2:'
  refute_output --partial 'sc-3'
  assert_output --partial 'would brief 2, refused 0'
  assert_equal "$(wc -l <"$NOTES_FIXTURE/model.log")" 2
  [ "$(cat "$PROJ/scratch/agent/README.md")" = "$before" ] || fail "a dry run wrote the sheet"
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
