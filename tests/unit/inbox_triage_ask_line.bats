#!/usr/bin/env bats
# agentctl-inbox-triage pass: the person's outbox line that names asks of one project moves to that
# project with no model, as a #p: tag does; asks on two projects, a session's line, an ask on a
# project the CLI does not know and a line with no ask go to the model (ar-7529). Sourced with notes
# and the router stubbed, so it runs without a built notes; the sweep against a real notes is
# tests/integ/inbox_triage/inbox_triage_outbox.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"; : >"$LOG/moved"
  say() { :; }
  note() { :; }
  split_waiting() { :; }
  read_board() { BOARD='{"projects":[],"rows":[]}'; }
  route() { jq -r '.[] | .from + " " + .text' <<<"$1" >>"$LOG/routed"; }
  notes() {
    case "$1 $2" in
      "outbox list") jq -c '[.[] | {raw: ("- [ ] " + .), text: ., project: null, look: null}]' <<<"$OB" ;;
      "outbox move")
        printf '%s %s\n' "$4" "$6" >>"$LOG/moved"
        [ "$4" != nowhere ] || return 3
        printf 'moved\n  line: %s\n' "$8" ;;
    esac
    return 0
  }
  for a in other/gbLMPs other/AF8i7p scratch/suqc44 nowhere/Zq81xw; do
    mkdir -p "$HOME/.agent/asks/${a%/*}"
    printf 'id: %s\nproject: %s\n' "${a#*/}" "${a%/*}" >"$HOME/.agent/asks/$a.md"
  done
}

@test "a line naming asks of one project moves there with no model; the rest go to the model (ar-7529)" {
  OB='["Wear the EPOC X headset: gbLMPs and AF8i7p. One wear covers both.", "both gbLMPs and suqc44 wait on it",
    "fix(asks): the card for gbLMPs reads wrong #from/agent-7", "only Zq81xw, whose project is no board", "a plain line, no ask here"]'
  pass
  run cat "$LOG/moved"
  assert_output $'other names an ask on other\nnowhere names an ask on nowhere'
  run cat "$LOG/routed"
  assert_output $'outbox both gbLMPs and suqc44 wait on it\noutbox fix(asks): the card for gbLMPs reads wrong #from/agent-7\noutbox only Zq81xw, whose project is no board\noutbox a plain line, no ask here'
}
