#!/usr/bin/env bats
# agentctl-inbox-triage: a project switched #inbox/off (Settings > Projects) keeps its inbox lines
# waiting (ar-6946). The real notes against a sandbox vault, as the other tests/integ/inbox_triage/*.bats files; without NOTES_BIN
# every case skips.

load 'common'

@test "a project switched #inbox/off keeps its lines waiting, a failed switches read stops the pass, and the other inbox is still swept" {
  sheet '- [ ] chore(build): one #low\n' ''
  notes projects --inbox scratch --set off
  run "$TRIAGE"
  assert_success
  run inbox
  assert_output --partial 'chore(build): one'
  notes projects --inbox scratch --set on
  run "$TRIAGE"
  assert_success
  run inbox
  refute_output --partial 'chore(build): one'
  # A failed read is a named error, never an empty list that switches every inbox back on.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$2" = --switches ] && { echo boom >&2; exit 2; }\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  sheet '- [ ] chore(build): two #low\n' ''
  run "$TRIAGE"
  assert_failure
  assert_output --partial 'notes projects --switches failed'
  run inbox
  assert_output --partial 'chore(build): two'
}
