#!/usr/bin/env bats
# store-sync, two hosts writing one ask (merge-ask.sh, merge-ask.awk): a settled side over a pending one, an answer over a
# cancel, and a step run twice in one status, each settled by its stamp with no lost file.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

@test "an ask answered on one host and cancelled on the other keeps the answer whole, from either side; a cancel of an ask already answered still goes to lost (ar-3439)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # JQ4maq: the judge answered it and it was delivered while the asking session closed its copy (2026-12-12)
    peer "h$1$2"; peer "k$1$2"
    ask "h$1$2" pending 'answer: ' 'judged_at: 2026-12-12T01:50:30-0800'
    on "h$1$2" >/dev/null; on "k$1$2" >/dev/null
    ask "h$1$2" answered 'answer: investigate' 'judged_at: 2026-12-12T01:50:30-0800' 'delivery: done'
    ask "k$1$2" cancelled 'answer: ' 'judged_at: 2026-12-12T01:50:30-0800' 'closed_reason: nothing left'
    if [ "$1" = a ]; then on "h$1$2" >/dev/null; run on "k$1$2"; else on "k$1$2" >/dev/null; run on "h$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: investigate'
    assert_line 'delivery: done'
    refute_line 'closed_reason: nothing left'
    [ -z "$(ls -A "$SANDBOX/h$1$2/.sync/lost" "$SANDBOX/k$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: an ask already answered, re-answered here and cancelled there, is a real clash
  peer m; peer n
  ask m answered 'answer: close'; on m >/dev/null; on n >/dev/null
  ask m answered 'answer: ship'
  ask n cancelled 'answer: '
  on m >/dev/null
  run on n
  assert_success
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'status: cancelled'
  run ls "$SANDBOX/n/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "two judge passes of one ask in one status merge key by key, the later judged_at winning, with no lost file, from either side; two answers still go to lost (ar-9190)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # OKgGJu: answered by the judge on two hosts 84 s apart; only the later pass was delivered
    peer "e$1$2"; peer "l$1$2"
    ask "e$1$2" pending 'answer: ' 'resume: ' 'judge_reason: ' 'judged_at: '
    on "e$1$2" >/dev/null; on "l$1$2" >/dev/null
    ask "e$1$2" answered 'answer: close' 'resume: run: agent-ask reopen' 'judge_reason: thin liquidity' 'judged_at: 2026-12-09T17:14:46-0800'
    ask "l$1$2" answered 'answer: close' 'resume: ' 'judge_reason: no premium' 'judged_at: 2026-12-09T17:16:10-0800' 'delivery: done'
    if [ "$1" = a ]; then on "e$1$2" >/dev/null; run on "l$1$2"; else on "l$1$2" >/dev/null; run on "e$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: close'
    assert_line 'resume: run: agent-ask reopen'
    assert_line 'judge_reason: no premium'
    assert_line 'judged_at: 2026-12-09T17:16:10-0800'
    assert_line 'delivery: done'
    refute_line 'judge_reason: thin liquidity'
    [ -z "$(ls -A "$SANDBOX/e$1$2/.sync/lost" "$SANDBOX/l$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: two passes that answer differently are a real disagreement, so the other side is lost
  peer m; peer n
  ask m pending 'answer: ' 'judged_at: '; on m >/dev/null; on n >/dev/null
  ask m answered 'answer: close' 'judged_at: 2026-12-09T17:14:46-0800'
  ask n answered 'answer: ship' 'judged_at: 2026-12-09T17:16:10-0800'
  on m >/dev/null
  run on n
  assert_success
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'answer: ship'
  run ls "$SANDBOX/n/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "an ask closed twice, or delivered twice, in one status keeps the earlier close or delivery, with no lost file, from either side (ar-10911)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # EedeH2: the human closed it and agent-ask closed it as moot 8 s later on another host (2026-12-30)
    peer "p$1$2"; peer "q$1$2"
    ask "p$1$2" pending 'answer: ' 'judged_at: 2026-12-30T00:32:58-0800'; on "p$1$2" >/dev/null; on "q$1$2" >/dev/null
    ask "p$1$2" cancelled 'answer: ' 'judged_at: 2026-12-30T00:32:58-0800' 'closed_at: 2026-12-30T11:30:35-0800' 'closed_reason: do not do this' 'closed_by: human'
    ask "q$1$2" cancelled 'answer: ' 'judged_at: 2026-12-30T00:32:58-0800' 'closed_at: 2026-12-30T11:30:43-0800' 'closed_reason: moot' 'closed_by: agent-ask'
    if [ "$1" = a ]; then on "p$1$2" >/dev/null; run on "q$1$2"; else on "q$1$2" >/dev/null; run on "p$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'closed_by: human'
    assert_line 'closed_reason: do not do this'
    refute_line 'closed_by: agent-ask'
    [ -z "$(ls -A "$SANDBOX/p$1$2/.sync/lost" "$SANDBOX/q$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
    # Jlj8QB: one judge answer, resumed on one host while the other was still delivering it (2026-12-30)
    peer "r$1$2"; peer "s$1$2"
    ask "r$1$2" answered 'answer: wait' 'judged_at: 2026-12-30T08:38:24-0800' 'resumed_at: ' 'delivery: '; on "r$1$2" >/dev/null; on "s$1$2" >/dev/null
    ask "r$1$2" answered 'answer: wait' 'judged_at: 2026-12-30T08:38:24-0800' 'resumed_at: 2026-12-30T08:38:38-0800' 'delivery: done' 'delivery_at: 2026-12-30T08:38:38-0800'
    ask "s$1$2" answered 'answer: wait' 'judged_at: 2026-12-30T08:38:24-0800' 'resumed_at: ' 'delivery: delivering' 'delivery_at: 2026-12-30T08:38:50-0800' 'human_answer: wait'
    if [ "$1" = a ]; then on "r$1$2" >/dev/null; run on "s$1$2"; else on "s$1$2" >/dev/null; run on "r$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'delivery: done'
    assert_line 'resumed_at: 2026-12-30T08:38:38-0800'
    assert_line 'human_answer: wait'
    [ -z "$(ls -A "$SANDBOX/r$1$2/.sync/lost" "$SANDBOX/s$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: two closes with one closed_at have no earlier side, so the other is lost
  peer m; peer n
  ask m pending 'answer: '; on m >/dev/null; on n >/dev/null
  ask m cancelled 'answer: ' 'closed_at: 2026-12-30T11:30:35-0800' 'closed_by: human'
  ask n cancelled 'answer: ' 'closed_at: 2026-12-30T11:30:35-0800' 'closed_by: agent-ask'
  on m >/dev/null
  run on n
  assert_success
  run ls "$SANDBOX/n/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "an ask one host settled wins whole over a judge pass on its pending copy, from either side (ar-6756)" {
  for pair in "a b" "b a"; do
    set -- $pair
    peer "s$1$2"; peer "j$1$2"
    ask "s$1$2" pending 'delivery: none' 'judge: human'
    on "s$1$2" >/dev/null; on "j$1$2" >/dev/null
    # Both sides rewrite delivery:, so the text merge cannot take them apart.
    ask "s$1$2" answered 'answer: close' 'delivery: done' 'judge: human'
    ask "j$1$2" pending 'delivery: tried' 'judge: take-recommend' 'judge_rule: ship_deploy'
    if [ "$1" = a ]; then on "s$1$2" >/dev/null; run on "j$1$2"; else on "j$1$2" >/dev/null; run on "s$1$2"; fi
    assert_success
    [ ! -f "$SANDBOX/j$1$2/.sync/conflict" ] && [ ! -f "$SANDBOX/s$1$2/.sync/conflict" ] || fail "a merge conflict was recorded ($pair)"
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: close'
    assert_line 'delivery: done'
    refute_line 'judge: take-recommend'
    refute_output --partial '<<<<<<<'
  done
  run cat "$SANDBOX/sab/.git/info/attributes"
  assert_line 'asks/*/*.md merge=ask'
}

@test "two settles of one ask that clash keep this side, file the other as lost, and the store goes on syncing (ar-6756)" {
  peer a; peer b
  ask a pending; on a >/dev/null; on b >/dev/null
  ask a answered 'answer: close'
  ask b answered 'answer: ship'
  on a >/dev/null
  run on b
  assert_success
  [ ! -f "$SANDBOX/b/.sync/conflict" ] || fail "b recorded a merge conflict"
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'answer: ship'
  run ls "$SANDBOX/b/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}
