# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# admission-table.sh - the one reader of admission.json, the table of every intake exemption (plan
# fleet-code P3, QUEUE.md "Admission"). Each row has an id, the layer that applies it, who, its trigger, what
# it skips, why and its owner. The code names a row by id at the place it would skip a check:
#
#   admission_exempt <id>    exit 0 when the row exists and is active, else 1
#
# A row that is absent or `active: false` is no exemption, so the check runs. With no readable table nothing
# is exempt and the first call says so: a missing table tightens intake, it never loosens it.
# Rust's reader is notes-cli `admission.rs`; both read the same file:
#   $AGENT_ADMISSION_FILE, else ~/.config/agentctl/admission.json (private overlay, .config/agentctl/).
# The tests point AGENT_ADMISSION_FILE at tests/fixtures/admission/admission.json (helpers/sandbox.bash,
# helpers/suite_home.bash); the real file is checked by tests/unit/agent_queue/admission_table.bats where the
# overlay is present (the private repo's admission-table workflow).

_ADMISSION_IDS='' _ADMISSION_LOADED=''

admission_file() { printf '%s\n' "${AGENT_ADMISSION_FILE:-$HOME/.config/agentctl/admission.json}"; }

_admission_load() {
  [ -z "$_ADMISSION_LOADED" ] || return 0
  _ADMISSION_LOADED=1
  local f
  f="$(admission_file)"
  if [ ! -r "$f" ] || ! _ADMISSION_IDS="$(jq -r '.exemptions | map(select(.active == true) | .id) | join(" ")' "$f" 2>/dev/null)"; then
    _ADMISSION_IDS=''
    echo "admission: $f is unreadable, so no intake exemption applies (the overlay's .config/agentctl/admission.json)" >&2
  fi
}

admission_exempt() {
  _admission_load
  [[ " $_ADMISSION_IDS " == *" $1 "* ]]
}
