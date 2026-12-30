# shellcheck shell=bash
# fleet-dispatch lib/sheet.sh: Joins an agent row to its board's decision sheet and hands one to the human, the bash side of fleet src/dispatch/sheet.rs that reconcile's settle of sheet answers calls.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# How a decision sheet's question opens (fleet src/ask/due.rs SHEET_Q, which writes it: sheet.rs), so settle tells a sheet's answer
# from any other ask's; agent_ask_standing_batch.bats fails when the two drift.
SHEET_Q='Decision sheet:'

# sheet_join <profile> <project> <row id> <recommendation> <line text> <board json> [old gate] -- the row as a line of its
# board's one open decision sheet (fleet src/dispatch/sheet.rs). The caller declares `local -A sheet_of=()`, which keeps
# the sheet each <profile>/<project> joined this run, since <board json> was read before it. rc 1 when no sheet took it.
sheet_join() {
  local aid
  aid=$(dispatch_store sheet-join --profile "$1" --project "$2" --id "$3" --rec "$4" --text "$5" --gate "${7:-}" \
    --sheet "${sheet_of[$1/$2]:-}" <<<"$6") || return 1
  sheet_of[$1/$2]=$aid
}

# sheet_row <profile> <project> <row id> <row body> [detail line]... -- hand the agent row to the human in place
# (sheet.rs to_human). rc 1 when notes would not retag it.
sheet_row() { dispatch_store sheet-row --profile "$1" --project "$2" --id "$3" --body "$4" -- "${@:5}"; }

# sheet_leave <profile> <project> <row id> <dead gate> <why> <board json> -- a row on a dead #ask/ gate no answer will
# settle joins its board's decision sheet, recommended leave, the dead gate off in the same write, so the human decides
# it with the rest: never a start, never a drop (only the human drops a row, P15), and never a row hidden for good on a
# gate that cannot clear, which starved tripped on each pass (ar-1815, ar-7481, hc-1712, nc-175; ar-8874). A sheet that
# will not take it leaves the gate for the next pass.
sheet_leave() {
  local prof=$1 p=$2 id=$3 g=$4 why=$5 board=$6
  if sheet_join "$prof" "$p" "$id" leave "$why" "$board" "$g"; then
    logline "put $p row $id on decision sheet ${sheet_of[$prof/$p]}: $why"
  else
    say "settle_answered_gates: $p row $id did not join its board's decision sheet ($why)"
  fi
}

# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8104 (P30) | system: dispatch
