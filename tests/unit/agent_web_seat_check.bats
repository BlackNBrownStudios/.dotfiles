#!/usr/bin/env bats
# agent-web's seat check (agent-web-seat-check, fleet src/web_check.rs), the probe of the Sentinel watch
# agent-web-seat: every tab timed against deploy-check.conf's WARM_MS, plus the web commands of the
# last 24 h whose audit outcome is not ok. agent-web-shot is a stub: no server, no Firefox.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  CHECK="$BATS_TEST_DIRNAME/../../.local/bin/agent-web-seat-check"
  S="$BATS_TEST_TMPDIR"
  printf 'COLD_MS=1000\nWARM_MS=300\n' >"$S/conf"
  # agent-web-shot: prints $S/shot.out, and exits $S/shot.rc with $S/shot.err on stderr when set.
  cat >"$S/shot" <<STUB
#!/bin/sh
echo "shot \$*" >>"$S/calls"
cat "$S/shot.out"
[ -e "$S/shot.err" ] && cat "$S/shot.err" >&2
exit \$(cat "$S/shot.rc" 2>/dev/null || echo 0)
STUB
  chmod +x "$S/shot"
  printf '210 agents.example #infra\n95 agents.example #home\n' >"$S/shot.out"
  now=$(date +%s)
  # An ok web write, a failed cli one and a failed web one older than the window: none counts.
  printf '{"at":%s,"actor":"k","action":"queue.bumped","target":"a","outcome":"ok","via":"web"}\n' "$now" >"$S/log.jsonl"
  printf '{"at":%s,"actor":"s","action":"item.returned","target":"b","outcome":"failed: no","via":"cli"}\n' "$now" >>"$S/log.jsonl"
  printf '{"at":%s,"actor":"k","action":"item.returned","target":"c","outcome":"failed: old","via":"web"}\n' $((now - 90000)) >>"$S/log.jsonl"
  export AGENT_WEB_DEPLOY_CHECK_CONF="$S/conf" AGENT_WEB_SHOT="$S/shot" AGENT_AUDIT_LOG="$S/log.jsonl"
}

@test "seat-check passes naming the slowest tab, at the warm budget, with no web command failed in 24 h" {
  run "$CHECK"
  assert_success
  assert_line 'tabs: 2 under 300 ms, slowest agents.example #infra 210 ms'
  assert_line 'commands: 0 web commands failed or refused in 24h'
  run cat "$S/calls"
  assert_output 'shot --login --kept --time --every-tab --budget 300'
}

@test "seat-check trips with a reason naming each tab over budget and each failed or refused web command" {
  printf 'agent-web-shot: over 300 ms: agents.example #infra 412 ms\nfirefox: a late shutdown line\n' >"$S/shot.err"
  echo 1 >"$S/shot.rc"
  printf '{"at":%s,"actor":"unsigned","action":"write.refused","target":"/api/x","outcome":"failed: origin","via":"web"}\n' "$(date +%s)" >>"$S/log.jsonl"
  run "$CHECK"
  assert_failure 1
  assert_line --partial 'reason: tabs over 300 ms: agents.example #infra 412 ms; 1 web commands failed in 24h, newest: '
  assert_line --partial 'write.refused /api/x failed: origin'
}

@test "seat-check reads unreadable, not a trip, when the browser run or the log cannot be read" {
  printf 'agent-web-shot: --login: no key\n' >"$S/shot.err"
  echo 1 >"$S/shot.rc"
  rm "$S/log.jsonl"
  run "$CHECK"
  assert_failure 2
  assert_line "unreadable: agent-web-shot exit 1: agent-web-shot: --login: no key; no audit log at $S/log.jsonl"
  refute_line --partial 'reason:'
}

@test "seat-check still trips on a failed command when the tabs cannot be timed" {
  printf 'agent-web-shot: --login: no key\n' >"$S/shot.err"
  echo 1 >"$S/shot.rc"
  printf '{"at":%s,"actor":"k","action":"send.failed","target":"s","outcome":"failed: missing t","via":"web"}\n' "$(date +%s)" >>"$S/log.jsonl"
  run "$CHECK"
  assert_failure 1
  assert_line --partial 'reason: 1 web commands failed in 24h'
}

@test "seat-check counts no failed web command from before the fix watermark SENTINEL_SINCE" {
  now=$(date +%s)
  printf '{"at":%s,"actor":"k","action":"board.tagged","target":"r","outcome":"failed: 409 Conflict","via":"web"}\n' $((now - 3600)) >>"$S/log.jsonl"
  SENTINEL_SINCE=$((now - 1800)) run "$CHECK"
  assert_success
  assert_line --regexp '^commands: 0 web commands failed or refused since the fix at [0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}$'
  SENTINEL_SINCE=$((now - 7200)) run "$CHECK"
  assert_failure 1
  assert_line --partial 'board.tagged r failed: 409 Conflict'
  assert_line --partial 'reason: 1 web commands failed since the fix at '
}

@test "seat-check keeps its 24 h window when SENTINEL_SINCE is older than it, 0 or not a number" {
  printf '{"at":%s,"actor":"k","action":"board.tagged","target":"r","outcome":"failed: 409 Conflict","via":"web"}\n' $(($(date +%s) - 72000)) >>"$S/log.jsonl"
  for w in $(($(date +%s) - 172800)) 0 abc ''; do
    SENTINEL_SINCE=$w run "$CHECK"
    assert_failure 1
    assert_line 'commands: 1 web commands failed or refused in 24h'
    refute_line --partial 'failed: old'
  done
}
