# shellcheck shell=bash
# Readers of a workflow's runs-on lines, shared by tests/unit/ci_gate.bats and tests/unit/ci_rust_runner.bats.

# runs_on <wf>: "<job> <runs-on>" for every job; "-" for a job with none (a reusable workflow call)
runs_on() {
  awk '/^jobs:$/ { on = 1; next }
    on && /^  [A-Za-z0-9_][A-Za-z0-9_-]*:$/ { if (job) print job, (r == "" ? "-" : r); job = substr($1, 1, length($1) - 1); r = ""; next }
    on && /^    runs-on: / { sub(/^    runs-on: */, ""); r = $0 }
    END { if (job) print job, (r == "" ? "-" : r) }' "$1"
}

# rust_runner <wf>: the runs-on the rust job must carry, the &pool choice with its 4-core set's
# variable after the pool's (ar-9048) when the registry holds its job container's image, else on the
# pool, which can load it (ar-11381); empty when the &pool expression has no pool variable to extend
rust_runner() {
  local pool set="vars.LINUX_RUNNER_RUST && (needs.image.outputs.full-image != '' && vars.LINUX_RUNNER_RUST || vars.LINUX_RUNNER_LIGHT)"
  pool=$(sed -nE '/^    runs-on: &pool /{s///p;q}' "$1")
  set=${pool/"&& vars.LINUX_RUNNER_LIGHT ||"/"&& vars.LINUX_RUNNER_LIGHT && $set ||"}
  [ "$set" = "$pool" ] || printf '%s\n' "$set"
}

# off_pool <wf>: jobs whose runner is not the pool or job-pod anchor, one a line (a literal label, a
# second definition of an anchor, a pasted expression); the rust job may carry rust_runner's choice
off_pool() {
  runs_on "$1" | awk -v rust="$(rust_runner "$1")" '$2 == "*pool" || $2 == "*job-pod" || $2 == "-" { next }
    $2 == "&pool" && !p++ { next } $2 == "&job-pod" && !j++ { next }
    $1 == "rust" && rust != "" && substr($0, 6) == rust { next } { print $1 }'
}
