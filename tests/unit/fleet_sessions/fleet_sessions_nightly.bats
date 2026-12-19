#!/usr/bin/env bats
# fleet-sessions NIGHTLY pages (lib/collect.sh main_rows, src/sessions/ledger.rs same_fact and release_green): a paged red
# that shrinks stays paged, and a repo read green releases its page so a red back later is new (ar-10615).
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 8

load 'common'

@test "end to end: a paged nightly red stays paged as it shrinks, and leaves once main is green (ar-10615)" {
  # 2026-12-19: fleet-agent image @93587bfe (red again at f40aff09) and shell tests were paged as one
  # fact; shell tests went green, the narrowed fact read unpaged, and two passes were handed the red
  # again, the second after 9ff87478 (run 50443867310) had turned it green.
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  red2="$(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit-tree -p "$red" -m 'fix: y (#876)' "$red^{tree}")"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  panel "$SANDBOX/wt"
  gh_script 'exit 1'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"; chmod +x "$SANDBOX/bin/fleet-assess"
  local reds
  reds="$(r Image success "$green" 1),$(r Image failure "$red" 2),$(r Image failure "$red" 3),$(r Tests success "$green" 1),$(r Tests failure "$red" 4)"

  # both red, paged as one fact
  ledger main "[$reds]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875), Tests @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].owners | length' "$SANDBOX/state.json")" = 0 ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate "$(jq -r '.main[0].id' "$SANDBOX/state.json")" "$(jq -r '.main[0].fact' "$SANDBOX/state.json")"

  # Tests goes green: the Image red left is the one paged, so the row reads escalated and no pass is handed it
  ledger main "[$reds,$(r Tests success "$red" 5)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = true ]

  # NEGATIVE CONTROL: Image green, then red at a new sha, is a new red to hand a pass
  ledger main "[$reds,$(r Tests success "$red" 5),$(r Image success "$red" 6),$(r Image failure "$red2" 7)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red2:0:8} (#876)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = false ]

  # Image's next run lands green (9ff87478): no NIGHTLY row
  ledger main "[$reds,$(r Tests success "$red" 5),$(r Image success "$red" 6)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main | length' "$SANDBOX/state.json")" = 0 ]

  # main read green, so the tick dropped the page: the same reds back at the same sha are a new fact
  ledger main "[$reds]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875), Tests @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = false ]
}
