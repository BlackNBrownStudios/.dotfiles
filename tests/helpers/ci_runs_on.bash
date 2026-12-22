# shellcheck shell=bash
# Readers of a workflow's runs-on lines, shared by tests/unit/ci_gate.bats and tests/unit/ci_rust_runner.bats.

# runs_on <wf>: "<job> <runs-on>" for every job; "-" for a job with none (a reusable workflow call)
runs_on() {
  awk '/^jobs:$/ { on = 1; next }
    on && /^  [A-Za-z0-9_][A-Za-z0-9_-]*:$/ { if (job) print job, (r == "" ? "-" : r); job = substr($1, 1, length($1) - 1); r = ""; next }
    on && /^    runs-on: / { sub(/^    runs-on: */, ""); r = $0 }
    END { if (job) print job, (r == "" ? "-" : r) }' "$1"
}

# set_runner <wf> <job>: the runs-on a job with a set of its own must carry, the &pool choice with
# the set's variable after the pool's: rust always on its 4-core set (ar-9048), ui on its fast-disk
# set when LINUX_RUNNER_UI is set and on the pool when not (hc-2270); empty when the &pool
# expression has no pool variable to extend, or for any other job
set_runner() {
  local pool set
  case $2 in
    rust) set='vars.LINUX_RUNNER_RUST' ;;
    ui) set='(vars.LINUX_RUNNER_UI || vars.LINUX_RUNNER_LIGHT)' ;;
    *) return 0 ;;
  esac
  pool=$(sed -nE '/^    runs-on: &pool /{s///p;q}' "$1")
  set=${pool/"&& vars.LINUX_RUNNER_LIGHT ||"/"&& vars.LINUX_RUNNER_LIGHT && $set ||"}
  [ "$set" = "$pool" ] || printf '%s\n' "$set"
}

# off_pool <wf>: jobs whose runner is not the pool or job-pod anchor, one a line (a literal label, a
# second definition of an anchor, a pasted expression); the rust and ui jobs may carry set_runner's choice,
# and queue-bin-hosted, which exists to build on GitHub's side for the hosted shards, its literal label (ar-11352)
off_pool() {
  runs_on "$1" | awk -v rust="$(set_runner "$1" rust)" -v ui="$(set_runner "$1" ui)" '$2 == "*pool" || $2 == "*job-pod" || $2 == "-" { next }
    $2 == "&pool" && !p++ { next } $2 == "&job-pod" && !j++ { next }
    $0 == "queue-bin-hosted ubuntu-24.04" { next }
    $1 == "rust" && rust != "" && substr($0, 6) == rust { next }
    $1 == "ui" && ui != "" && substr($0, 4) == ui { next } { print $1 }'
}
