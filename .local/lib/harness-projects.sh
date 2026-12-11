# shellcheck shell=bash
# harness-projects.sh -- the one reader of a harness's project allowlist (harnesses.json `projects`) and of where a sandboxed harness keeps its runs,
# sourced by fleet-dispatch (route, gateway_launch), fleet-bench (canary queue) and
# agentctl-session-outcomes (harness_run_dbs) and agentctl-tmp-gc (harness_run_dirs, reaps each run's tmp).
#
# A harness whose provider may train on prompts (ocfree, OpenCode's free models) or review them (agy) carries public
# input only, so its `projects` names the public projects it may read; a harness with no `projects`
# takes every project. Why: the human kept free-endpoint training on (2026-11-11) for public input
# only, and a private or client repo must never reach those models.

# harness_project_why <map> <harness> <project> -> why the harness may not run that project's work, and
# rc 1 when its list leaves the project out; nothing and rc 0 when it may. rc 2 with the reason when the
# allowlist cannot be read: an unreadable map, a harness the map does not have, or a `projects` that is
# not a list of names. fleet-dispatch refuses on any nonzero rc (fail closed); the canary queue skips a
# task only on rc 1 and leaves the rest to that refusal.
harness_project_why() {
  local v
  v=$(jq -r --arg h "$2" --arg p "$3" '.harnesses[$h] | if type != "object" then "unread"
      elif has("projects") | not then "ok"
      elif (.projects | type) != "array" or any(.projects[]; type != "string" or . == "") then "bad"
      elif .projects | index([$p]) then "ok"
      elif .projects == [] then "none"
      else "out " + (.projects | join(",")) end' "$1" 2>/dev/null) || v=unread
  case "$v" in
    ok) return 0 ;;
    unread) echo "its project allowlist cannot be read from $1"; return 2 ;;
    bad) echo "its projects in $1 is not a list of project names"; return 2 ;;
    none) echo "its projects in $1 allows no project"; return 1 ;;
  esac
  echo "it takes only ${v#out } work (projects in $1), and this is ${3:-an item with no project}"
  return 1
}

# harness_has_allowlist <map> <harness> -> rc 0 when the harness carries a `projects` key at all, so it is
# public-only (a malformed or empty list counts: harness_project_why refuses it). The one place that asks,
# so gateway_launch does not read the key itself. rc 1 also covers a map that cannot be read or a harness it
# lacks, so a caller runs harness_project_why first, which refuses those (rc 2).
harness_has_allowlist() {
  jq -e --arg h "$2" '.harnesses[$h] | type == "object" and has("projects")' "$1" >/dev/null 2>&1
}

# harness_run_dir <map> <harness> -> where a sandboxed opencode harness keeps its runs' data
# (XDG_DATA_HOME, <dir>/data), cache, state and tmp: <config_dir>/run, inside the config_dir its
# sandbox leaves writable, so the shared opencode.db stays masked. Its sessions are in <dir>/data/opencode/opencode.db, which
# agentctl-session-outcomes reads beside the shared one (harness_run_dbs).
harness_run_dir() {
  jq -r --arg h "$2" '.harnesses[$h].config_dir // empty | sub("^~"; env.HOME) | sub("/+$"; "") + "/run"' "$1"
}

# harness_run_dirs <map> -> the run dir of each harness that runs in its own lane sandbox, one a line.
harness_run_dirs() {
  jq -r '.harnesses // {} | to_entries[] | select(.value.sandbox and .value.config_dir) | .key' "$1" 2>/dev/null |
    while IFS= read -r h; do harness_run_dir "$1" "$h"; done
}

# harness_run_dbs <map> -> the opencode.db of each harness that runs in its own lane sandbox, one a line.
harness_run_dbs() {
  harness_run_dirs "$1" | while IFS= read -r d; do printf '%s/data/opencode/opencode.db\n' "$d"; done
}
