#!/usr/bin/env bats
# agentctl-inbox-triage pass: a check(validate) outbox or inbox line that names a live or done
# validate item never becomes a board row of its own, decided in code from the validate item's
# review_pr (lib/rowref.sh; ar-11176: triage promoted ar-10984 (.dotfiles#6593) 16h after merge and
# ar-11098 (.dotfiles#6702) for old head 6e387821). Sourced with notes, the board and the router
# stubbed against the real agent-queue binary and a throwaway AGENT_QUEUE_DIR.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  ln -sf "$REPO_ROOT/.local/bin/agent-queue" "$SANDBOX/bin/agent-queue"
  export AGENT_QUEUE_DIR="$BATS_TEST_TMPDIR/queue"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done}
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  : >"$LOG/typed"; : >"$LOG/routed"; : >"$LOG/moved"; : >"$LOG/dropped"; : >"$LOG/said"
  say() { printf '%s\n' "$*" >>"$LOG/said"; }
  note() { :; }
  split_waiting() { :; }
  budget_batch() { echo 40; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":1},{"project":"other","inbox":1}],"rows":[]}'; }
  OB='[]'
  INBOX='[]'
  notes() {
    case "$1 $2" in
      "outbox list") printf '%s\n' "$OB" ;;
      "outbox move")
        local p='' raw=''
        shift 2
        while [ $# -gt 0 ]; do
          case "$1" in
            --project) p="$2"; shift 2 ;;
            --why) shift 2 ;;
            --) raw="$2"; break ;;
            *) shift ;;
          esac
        done
        printf '%s\t%s\n' "$p" "$raw" >>"$LOG/moved"
        printf 'moved\n  line: %s\n' "$raw" ;;
      "outbox drop")
        local why='' raw=''
        shift 2
        while [ $# -gt 0 ]; do
          case "$1" in
            --why) why="$2"; shift 2 ;;
            --) raw="$2"; break ;;
            *) shift ;;
          esac
        done
        printf 'outbox\t%s\t%s\n' "$why" "$raw" >>"$LOG/dropped" ;;
      "ptask "*)
        local p="$2" why='' raw=''
        shift 2
        case " $* " in
          *" inbox drop "*)
            while [ $# -gt 0 ]; do
              case "$1" in
                --why) why="$2"; shift 2 ;;
                --) raw="$2"; break ;;
                *) shift ;;
              esac
            done
            printf '%s\t%s\t%s\n' "$p" "$why" "$raw" >>"$LOG/dropped" ;;
        esac ;;
    esac
    return 0
  }
  project_inbox() { [ "$1" = scratch ] && printf '%s\n' "$INBOX" || echo '[]'; }
  file_typed() { printf '%s\n' "$3" >>"$LOG/typed"; }
  route() { jq -r '.[] | .from + "\t" + .text' <<<"$1" >>"$LOG/routed"; }
}

# qitem <subdir> <slug> <header line>...: write one queue item file under AGENT_QUEUE_DIR/<subdir>.
qitem() {
  local sub="$1" slug="$2"; shift 2
  mkdir -p "$AGENT_QUEUE_DIR/$sub"
  {
    printf 'slug: %s\nproject: agent-runtime\nmode: oneshot\npriority: high\nqueued: 2026-12-20T10:00:00Z\n' "$slug"
    local h
    for h in "$@"; do printf '%s\n' "$h"; done
    printf -- '---\ncheck(validate): %s\n' "$slug"
  } >"$AGENT_QUEUE_DIR/$sub/20261220-100000-$slug.md"
}

@test "outbox: a check(validate) line naming a live validate item (by review_pr) is dropped, never moved or filed (ar-11176)" {
  qitem queued validate-ar-10800-6e387821 'tags: validate' 'review_pr: kblack0610/.dotfiles#6702' 'from: auto:validate'
  qitem running validate-ar-10801-abcdef12 'tags: validate' 'review_pr: kblack0610/.dotfiles#6703' 'from: auto:validate'
  OB="$(jq -cn '[
    {raw: "- [ ] #agent #p:scratch #from/ar-10800 #origin/agent-queue check(validate): ar-10800, .dotfiles#6702 #high",
     text: "#agent #p:scratch #from/ar-10800 #origin/agent-queue check(validate): ar-10800, .dotfiles#6702 #high",
     details: ["This is agent-queue item validate-ar-10800-6e387821: a review by a second agent of PR kblack0610/.dotfiles#6702, the work of queue item ar-10800, before it lands.", "item: validate-ar-10800-6e387821"],
     project: "scratch", look: null, question: null},
    {raw: "- [ ] #agent #p:scratch #from/ar-10801 #origin/agent-queue check(validate): ar-10801, .dotfiles#6703 #high",
     text: "#agent #p:scratch #from/ar-10801 #origin/agent-queue check(validate): ar-10801, .dotfiles#6703 #high",
     details: ["item: validate-ar-10801-abcdef12"],
     project: "scratch", look: null, question: null}
  ]')"
  pass
  assert_equal "$LINES_DROPPED" 2
  assert_equal "$ROUTED" 0
  assert_equal "$FILED" 0
  run cat "$LOG/moved" "$LOG/typed" "$LOG/routed"
  assert_output ''
  run cat "$LOG/dropped"
  assert_line --partial $'outbox\talready in agent-queue: validate item validate-ar-10800-6e387821 is queued for kblack0610/.dotfiles#6702\t'
  assert_line --partial $'outbox\talready in agent-queue: validate item validate-ar-10801-abcdef12 is running for kblack0610/.dotfiles#6703\t'
}

@test "outbox: a check(validate) line naming a done/merged or superseded validate item is dropped, never becomes a second board row (ar-11176)" {
  qitem done/2026-12-20 validate-ar-10500-12345678 'tags: validate' 'review_pr: kblack0610/.dotfiles#6593' 'from: auto:validate' 'status: ok' 'finished: 2026-12-20T11:00:00Z'
  qitem done/2026-12-20 validate-ar-10800-6e387821 'tags: validate' 'review_pr: kblack0610/.dotfiles#6702' 'from: auto:validate' 'status: duplicate' 'finished: 2026-12-20T12:00:00Z'
  OB="$(jq -cn '[
    {raw: "- [ ] #agent #p:scratch #from/ar-10500 #origin/agent-queue check(validate): ar-10500, .dotfiles#6593 #high",
     text: "#agent #p:scratch #from/ar-10500 #origin/agent-queue check(validate): ar-10500, .dotfiles#6593 #high",
     details: ["This is agent-queue item validate-ar-10500-12345678: a review by a second agent of PR kblack0610/.dotfiles#6593, before it lands.", "item: validate-ar-10500-12345678"],
     project: "scratch", look: null, question: null},
    {raw: "- [ ] #agent #from/ar-10800 #origin/agent-queue check(validate): ar-10800, .dotfiles#6702 #high",
     text: "#agent #from/ar-10800 #origin/agent-queue check(validate): ar-10800, .dotfiles#6702 #high",
     details: ["item: validate-ar-10800-6e387821"],
     project: null, look: null, question: null}
  ]')"
  pass
  assert_equal "$LINES_DROPPED" 2
  assert_equal "$ROUTED" 0
  assert_equal "$FILED" 0
  run cat "$LOG/moved" "$LOG/typed" "$LOG/routed"
  assert_output ''
  run cat "$LOG/dropped"
  assert_line --partial $'outbox\talready in agent-queue: validate item validate-ar-10500-12345678 is done (ok) for kblack0610/.dotfiles#6593\t'
  assert_line --partial $'outbox\talready in agent-queue: validate item validate-ar-10800-6e387821 is done (duplicate) for kblack0610/.dotfiles#6702\t'
}

@test "inbox: a check(validate) line already in a project's Inbox (with brief or PR ref only) is dropped by review_pr and never reaches typed path or router" {
  qitem queued validate-ar-1-11111111 'tags: validate' 'review_pr: kblack0610/.dotfiles#6702' 'from: auto:validate'
  qitem done/2026-11-03 validate-ar-2-22222222 'tags: validate' 'review_pr: kblack0610/.dotfiles#6593' 'from: auto:validate' 'status: ok' 'finished: 2026-11-03T11:00:00Z'
  INBOX="$(jq -cn '[
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-1 check(validate): ar-1, .dotfiles#6702 #high",
     text: "#agent #from/ar-1 check(validate): ar-1, .dotfiles#6702 #high",
     details: ["This is agent-queue item validate-ar-1-11111111: a review by a second agent of PR kblack0610/.dotfiles#6702, the work of queue item ar-1, before it lands."],
     typed: true},
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-2 check(validate): ar-2, .dotfiles#6593 #high",
     text: "#agent #from/ar-2 check(validate): ar-2, .dotfiles#6593 #high",
     details: [],
     typed: true},
    {from: "scratch",
     raw: "- [ ] chore(build): drop the old cache #low",
     text: "chore(build): drop the old cache #low",
     details: [],
     typed: true}
  ]')"
  pass
  assert_equal "$LINES_DROPPED" 2
  run cat "$LOG/dropped"
  assert_line --partial $'scratch\talready in agent-queue: validate item validate-ar-1-11111111 is queued for kblack0610/.dotfiles#6702\t'
  assert_line --partial $'scratch\talready in agent-queue: validate item validate-ar-2-22222222 is done (ok) for kblack0610/.dotfiles#6593\t'
  run cat "$LOG/typed"
  assert_output 'chore(build): drop the old cache #low'
  run cat "$LOG/routed"
  assert_output ''
}

@test "negative controls: a validate line with no matching review_pr, an author item without review_pr, a mismatched review_pr, or a non-validate line still routes normally" {
  qitem done/2026-12-20 ar-900 'pr: kblack0610/.dotfiles#9999' 'merged: abcdef123456' 'status: ok' 'finished: 2026-12-20T11:00:00Z'
  qitem queued validate-ar-1-11111111 'tags: validate' 'review_pr: kblack0610/.dotfiles#6593' 'from: auto:validate'
  qitem queued menus 'from: human'
  INBOX="$(jq -cn '[
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-900 check(validate): ar-900, .dotfiles#9999 #high",
     text: "#agent #from/ar-900 check(validate): ar-900, .dotfiles#9999 #high",
     details: ["item: validate-ar-900-deadbeef"],
     typed: true},
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-901 check(validate): ar-901, .dotfiles#9998 #high",
     text: "#agent #from/ar-901 check(validate): ar-901, .dotfiles#9998 #high",
     details: ["item: validate-ar-1-11111111"],
     typed: true},
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-10984 fix(inbox-triage): a check(validate) outbox line never becomes a row #high",
     text: "#agent #from/ar-10984 fix(inbox-triage): a check(validate) outbox line never becomes a row #high",
     details: [],
     typed: true},
    {from: "scratch",
     raw: "- [ ] #agent #from/menus feat(menu): menus #high",
     text: "#agent #from/menus feat(menu): menus #high",
     details: ["item: menus"],
     typed: true}
  ]')"
  pass
  assert_equal "$LINES_DROPPED" 0
  run cat "$LOG/dropped"
  assert_output ''
  run cat "$LOG/routed"
  assert_line $'scratch\t#agent #from/ar-900 check(validate): ar-900, .dotfiles#9999 #high'
  assert_line $'scratch\t#agent #from/ar-901 check(validate): ar-901, .dotfiles#9998 #high'
  assert_line $'scratch\t#agent #from/ar-10984 fix(inbox-triage): a check(validate) outbox line never becomes a row #high'
  assert_line $'scratch\t#agent #from/menus feat(menu): menus #high'
}

@test "dry-run and --project filter: --dry-run prints would drop without dropping, and --project leaves other projects' outbox validate lines alone" {
  qitem queued validate-ar-1-11111111 'tags: validate' 'review_pr: o/r#1' 'from: auto:validate'
  qitem queued validate-ar-2-22222222 'tags: validate' 'review_pr: o/r#2' 'from: auto:validate'
  OB="$(jq -cn '[
    {raw: "- [ ] #agent #p:scratch #from/ar-1 check(validate): ar-1, r#1 #high",
     text: "#agent #p:scratch #from/ar-1 check(validate): ar-1, r#1 #high",
     details: ["item: validate-ar-1-11111111"],
     project: "scratch", look: null, question: null},
    {raw: "- [ ] #agent #p:other #from/ar-2 check(validate): ar-2, r#2 #high",
     text: "#agent #p:other #from/ar-2 check(validate): ar-2, r#2 #high",
     details: ["item: validate-ar-2-22222222"],
     project: "other", look: null, question: null}
  ]')"
  DRY=1 ONLY=scratch run pass
  assert_success
  assert_output --partial 'would drop [outbox] - [ ] #agent #p:scratch #from/ar-1 check(validate): ar-1, r#1 #high (already in agent-queue: validate item validate-ar-1-11111111 is queued for o/r#1)'
  refute_output --partial 'ar-2, r#2'
  run cat "$LOG/dropped" "$LOG/moved" "$LOG/routed"
  assert_output ''
}

@test "fail-closed: when agent-queue cannot be read, a check(validate) line is held out of the pass, neither dropped nor moved or routed" {
  agent-queue() { return 75; }
  OB="$(jq -cn '[
    {raw: "- [ ] #agent #p:scratch #from/ar-1 check(validate): ar-1, .dotfiles#6702 #high",
     text: "#agent #p:scratch #from/ar-1 check(validate): ar-1, .dotfiles#6702 #high",
     details: ["item: validate-ar-1-6e387821"],
     project: "scratch", look: null, question: null},
    {raw: "- [ ] #p:scratch a normal outbox line",
     text: "#p:scratch a normal outbox line",
     details: [],
     project: "scratch", look: null, question: null}
  ]')"
  INBOX="$(jq -cn '[
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-2 check(validate): ar-2, .dotfiles#6593 #high",
     text: "#agent #from/ar-2 check(validate): ar-2, .dotfiles#6593 #high",
     details: [],
     typed: true}
  ]')"
  local rc=0; pass || rc=$?   # not `run`: the reasons live in this shell
  assert_equal "$rc" 1
  run printf '%s\n' "${_AGENT_PROOF_WHY[@]}"
  assert_line 'validate: agent-queue show validate-ar-1-6e387821 failed (exit 75)'
  assert_line 'validate: agent-queue list failed (exit 75)'
  run cat "$LOG/dropped"
  assert_output ''
  run cat "$LOG/moved"
  assert_output $'scratch\t- [ ] #p:scratch a normal outbox line'
  run cat "$LOG/typed" "$LOG/routed"
  assert_output ''
  run cat "$LOG/said"
  assert_output --partial 'agent-queue show validate-ar-1-6e387821 failed (exit 75)'
  assert_output --partial 'agent-queue list failed (exit 75)'
}

@test "a detail naming another PR never drops the line's own PR, and a line a person typed is never dropped" {
  qitem done/2026-12-20 validate-ar-1-11111111 'tags: validate' 'review_pr: o/r#100' 'status: ok' 'finished: 2026-12-20T11:00:00Z'
  INBOX="$(jq -cn '[
    {from: "scratch",
     raw: "- [ ] #agent #from/ar-2 check(validate): ar-2, r#200 #high",
     text: "#agent #from/ar-2 check(validate): ar-2, r#200 #high",
     details: ["follows o/r#100"],
     typed: true},
    {from: "scratch",
     raw: "- [ ] check(validate): did o/r#100 really fix the menu",
     text: "check(validate): did o/r#100 really fix the menu",
     details: [],
     typed: true}
  ]')"
  pass
  assert_equal "$LINES_DROPPED" 0
  run cat "$LOG/dropped"
  assert_output ''
  run cat "$LOG/typed" "$LOG/routed"
  assert_output --partial 'check(validate): ar-2, r#200 #high'
  assert_output --partial 'check(validate): did o/r#100 really fix the menu'
}
