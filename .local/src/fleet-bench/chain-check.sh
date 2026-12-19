# shellcheck shell=bash
# chain-check.sh - a chain-<key> watch probe's verdict and evidence: chain_check grades `fleet-bench chain --check`.
# Sourced by fleet-bench; split out because fleet-bench is at its file cap (shape-grow).

# chain_check <json> <counts> -> store kpi-past, then an `unreadable:` line naming each bounded KPI of
# <json> that <counts> holds no reading of (`<key>=?`, or no `<key>=` line), exit 2: a KPI that
# could not be counted is not one under its bound, and Sentinel reads the line as UNKNOWN (ar-5413).
# A KPI past its bound still exits 1 first. A share over nothing (`<key>=-`) is null in <json> too,
# but read, so it is no unreadable one.
# Past its bound, doctor_fail also prints `RED <doctor line>` for each FAIL it counts: the sentinel keys a red on its first
# RED line (routes.rs watch_red_sig), so a doctor fault that trips the watch after a fixed one is a new red with its own fix
# ladder, not the old row reopened. Keyed on the watch name, five unrelated faults reopened one row seven times and read as
# a fix that did not hold (ar-9329). A fault already standing owns the red until it clears; the rest show as evidence.
# Past its bound, epic_idle_h prints `RED epic <project>/<id>: ...` for each epic idle past it (store epic-idle --reds) as evidence;
# its manifest's fault: '^RED (epic) ' keeps one cause, so its alert route's one ask owns every line (ar-10498).
# Past its bound, ready_unstarted_h prints `RED ready <project>:<key>: ...` for each ready row past it, with dispatch's reason (chain_ready --reds).
chain_check() {
  local unread
  bench_store kpi-past <<<"$1" || {
    [ "$(jq -r '.doctor_fail.status // empty' <<<"$1")" != past ] || doctor_fails | sed 's/^FAIL[[:space:]]*/RED  /'
    [ "$(jq -r '.epic_idle_h.status // empty' <<<"$1")" != past ] || epics_idle_json "$(now)" "" --reds "$(jq -r '.epic_idle_h.threshold' <<<"$1")"
    [ "$(jq -r '.ready_unstarted_h.status // empty' <<<"$1")" != past ] || chain_ready "$(now)" --reds "$(jq -r '.ready_unstarted_h.threshold' <<<"$1")"
    return 1
  }
  unread=$(jq -r --arg c "$2" '($c | split("\n") | map(select(test("^[a-z0-9_]+=") and (endswith("=?") | not)) | sub("=.*"; ""))) as $read
    | [to_entries[] | select(.value.bound != null and (.key | IN($read[]) | not)) | .key] | join(" ")' <<<"$1") || unread='?'
  [ -z "$unread" ] || { echo "unreadable: $unread could not be counted"; return 2; }
}
