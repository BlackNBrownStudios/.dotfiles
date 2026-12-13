# shellcheck shell=bash
# The setup and helpers fleet_dispatch_row_state.bats and its parts share, so CI shards can spread the parts (ar-9351).

# contract_board -- game agent rows, one per state of the table with a live owner (gm-*) and one per unowned shape (go-*),
# with what each needs: an item, an ask, rbw, verdicts, inbox-plan on; and one row of arc, a project that is off.
contract_board() {
  kpi_bar 0
  export DISPATCH_OFF_PROJECTS=arc
  mkdir -p "$SANDBOX/repos/arc"
  project game beta "$SANDBOX/repos/game"
  project arc beta "$SANDBOX/repos/arc"
  gate_rbw
  gate_ask a1 pending
  stub agentctl 'exit 0'
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): queued already $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): the parent $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] fix(game): a child of gm-3 $T #of/gm-3 <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): years out $T #at/2099-01-01/0000 <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): waits on the ask $T #ask/a1 <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): after a startable row $T #after/gm-1 <!-- id:gm-7 -->"
  row game agent gm-8 "- [ ] fix(game): a key the human was asked for $T #rbw/infra/key1 <!-- id:gm-8 -->"
  # gm-13 was skipped on its old text: the edit is judged afresh, so that skip no longer holds it.
  row game agent gm-13 "- [ ] fix(game): skipped before its edit $T <!-- id:gm-13 -->"
  row game agent gm-10 "- [ ] feat(game): split me first $T #plan <!-- id:gm-10 -->"
  # gm-11 is tier 3 with no worker tag: the tier-3 gate takes it (t3_picks), so dispatch owns it (mighty-dawn P5).
  row game agent gm-11 "- [ ] fix(game): a tier-3 row #tier/3 <!-- id:gm-11 -->"
  # gm-12 needs shaping but already waits on an ask, whose answer decides it.
  row game agent gm-12 "- [ ] feat(game): split me, asked already $T #plan #ask/a1 <!-- id:gm-12 -->"
  row arc agent ar-1 "- [ ] fix(arc): the cabinet light $T <!-- id:ar-1 -->"
  row game agent go-1 "- [/] fix(game): started with no item $T <!-- id:go-1 -->"
  row game agent go-3 "- [ ] design(game): a new menu look $T #low <!-- id:go-3 -->"
  row game agent go-4 "- [ ] fix(game): a playtest tier no worker takes #tier/3 <!-- id:go-4 -->"
  row game agent go-5 "- [ ] fix(game): after a row that is gone $T #after/gx-404 <!-- id:go-5 -->"
  row game agent go-6 "- [ ] fix(game): a key nobody asked for $T #rbw/infra/key2 <!-- id:go-6 -->"
  # go-7's waits skip names an open row, and the judge read the rest as one it would start: route gates it on that row.
  row game agent go-7 "- [ ] fix(game): waits on another row $T <!-- id:go-7 -->"
  row game agent go-8 "- [ ] fix(game): failed and held $T <!-- id:go-8 -->"
  row game agent go-9 "- [ ] fix(game): after an unowned row $T #after/go-4 <!-- id:go-9 -->"
  row game agent go-10 "- [ ] fix(game): one half of a cycle $T #after/go-11 <!-- id:go-10 -->"
  row game agent go-11 "- [ ] fix(game): the other half $T #after/go-10 <!-- id:go-11 -->"
  row game agent go-13 "- [ ] fix(game): a judge skip with no exit $T <!-- id:go-13 -->"
  # go-14 was skipped twice: its latest skip's rule says what it is.
  row game agent go-14 "- [ ] fix(game): skipped twice $T <!-- id:go-14 -->"
  board_item gm-2 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  stub agent-ask 'printf "q1\tgame\t\tpending\tquestion\tAdd infra/key1 and infra/key20 to rbw?\n"'   # key20 is not key2: an ask names a key as a whole word
  verdict game agent go-13 skip
  verdict game agent go-14 skip
  verdict game agent gm-4 dispatch
  verdict game agent gm-13 skip
  verdict game agent go-7 skip
  verdict game agent go-8 failed
  jq -c 'if .key == "go-7" then .rule = "waits" | .reason = "waits on gm-1 landing"
    elif .key == "go-8" then .hold = true
    elif .key == "go-13" then .rule = "prod-write" | .reason = "writes prod data" elif .key == "gm-13" then .line = "an older text" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  verdict game agent go-14 skip
  { head -n -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl"; tail -n 1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -c '.rule = "bundle" | .reason = "two tasks in one"'; } > "$SANDBOX/v" \
    && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

# route_board -- policy rules for each move, inbox-plan off, a ready row (gm-1) and one row per move route takes: gr-1's
# plan-rule skip is shaping, gr-2's needs-person skip names its capability (the decision sheet), gr-3's waits skip
# names gm-1. agent-ask is the sheet_asks fake.
# moves_of <key>... -> `<key> <state> <live> <move>` per named agent row, as row-state reads it
moves_of() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r --args '.rows[] | select(.key | IN($ARGS.positional[])) | "\(.key) \(.state) \(.live) \(.move // "-")"' "$@" | sort
}
route_board() {
  kpi_bar 0
  printf '%s\n' '- (needs-person) a device run' '- (waits) waits on another' '- (bundle) several tasks' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  sheet_asks
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gr-1 "- [ ] fix(game): two tasks in one $T <!-- id:gr-1 -->"
  row game agent gr-2 "- [ ] fix(game): a device run $T <!-- id:gr-2 -->"
  row game agent gr-3 "- [ ] fix(game): after the plain one $T <!-- id:gr-3 -->"
  skipv gr-1 bundle; skipv gr-2 needs-person; skipv gr-3 waits 'waits on gm-1 landing'
}

# lab_board -- game (listed, a ready row) beside lab, a project with no lab stage, so dispatch lists none of its rows:
# lb-1 and lb-2 with no gate, lb-3 the human left on a sheet. agent-ask is the sheet_asks fake.
lab_board() {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  project lab '' "$SANDBOX/repos/lab"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  sheet_asks
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row lab agent lb-1 "- [ ] fix(lab): the first $T <!-- id:lb-1 -->"
  row lab agent lb-2 "- [ ] fix(lab): the second $T <!-- id:lb-2 -->"
  row lab agent lb-3 "- [ ] fix(lab): the human left it $T #ask/sheet5/left <!-- id:lb-3 -->"
}
# lab_states -> `<key> <state> <live> <move>` per row of lab_board, as row-state reads it
lab_states() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r '.rows[] | select(.key | IN("gm-1", "lb-1", "lb-2", "lb-3")) | "\(.key) \(.state) \(.live) \(.move // "-")"' | sort
}
