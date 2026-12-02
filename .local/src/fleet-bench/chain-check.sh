# shellcheck shell=bash
# chain-check.sh - a chain-<key> watch probe's verdict and evidence: chain_check grades `fleet-bench chain --check`.
# Sourced by fleet-bench (its kpi_past); split out because fleet-bench is at its file cap (shape-grow).

# chain_check <json> <counts> -> kpi_past, then an `unreadable:` line naming each bounded KPI of
# <json> that <counts> holds no reading of (`<key>=?`, or no `<key>=` line), exit 2: a KPI that
# could not be counted is not one under its bound, and Sentinel reads the line as UNKNOWN (ar-5413).
# A KPI past its bound still exits 1 first. A share over nothing (`<key>=-`) is null in <json> too,
# but read, so it is no unreadable one.
chain_check() {
  local unread
  kpi_past "$1" || return 1
  unread=$(jq -r --arg c "$2" '($c | split("\n") | map(select(test("^[a-z0-9_]+=") and (endswith("=?") | not)) | sub("=.*"; ""))) as $read
    | [to_entries[] | select(.value.bound != null and (.key | IN($read[]) | not)) | .key] | join(" ")' <<<"$1") || unread='?'
  [ -z "$unread" ] || { echo "unreadable: $unread could not be counted"; return 2; }
}
