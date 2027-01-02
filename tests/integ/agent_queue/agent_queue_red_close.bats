#!/usr/bin/env bats
# A red's close ok as the queue runs it (fleet src/queue/redclose.rs). The checks' own cases are its Rust tests.

load 'common'
bats_require_minimum_version 1.5.0

@test "a fix(unit) item with no red tag closes ok only once systemctl stops listing its unit as failed (ar-13566)" {
  cat > "$SANDBOX/bin/systemctl" <<'STUB'
#!/usr/bin/env bash
case "$*" in
  *list-units*) cat "$SANDBOX/failed" ;;
  *Result*) echo exit-code ;;
  *LoadState*) echo loaded ;;
  *Transient*) echo no ;;
esac
STUB
  chmod +x "$SANDBOX/bin/systemctl"
  export SANDBOX
  echo 'foo.service loaded failed failed Foo' > "$SANDBOX/failed"
  "$AQ" add --project game --running --slug unit --tags cleanup "fix(unit): foo.service failed: exit-code" >/dev/null
  run "$AQ" store red-close-check --dir "$AGENT_QUEUE_DIR" --slug unit
  assert_failure 6
  assert_output --partial 'systemctl --user still lists unit foo.service as failed (exit-code)'
  run "$AQ" move unit done --status ok
  assert_failure 6
  [ -n "$(item running unit)" ] || fail "a refused close moved the item"
  # NEGATIVE CONTROL: another unit's failure holds nothing.
  echo 'bar.service loaded failed failed Bar' > "$SANDBOX/failed"
  run "$AQ" move unit done --status ok
  assert_success
  [ -n "$(done_item unit)" ] || fail "the item did not close once its unit cleared"
}
