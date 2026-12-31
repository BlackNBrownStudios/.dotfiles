# shellcheck shell=bash
# Readers of a workflow's runs-on lines, shared by tests/unit/ci_gate.bats and tests/unit/ci_rust_runner.bats.

# runs_on <wf>: "<job> <runs-on>" for every job; "-" for a job with none (a reusable workflow call)
runs_on() {
  awk '/^jobs:$/ { on = 1; next }
    on && /^  [A-Za-z0-9_][A-Za-z0-9_-]*:$/ { if (job) print job, (r == "" ? "-" : r); job = substr($1, 1, length($1) - 1); r = ""; next }
    on && /^    runs-on: / { sub(/^    runs-on: */, ""); r = $0 }
    END { if (job) print job, (r == "" ? "-" : r) }' "$1"
}

# the runs-on the rust job must carry: the image job's rust-pod (its 4-core set, set only with its
# container's image, ar-11381), else hosted, never the 1-core pool; its lint part is always hosted (ar-12683)
RUST_RUNNER='${{ fromJSON(matrix.part != '\''lint'\'' && needs.image.outputs.rust-pod || '\''"ubuntu-24.04"'\'') }}'

# off_pool <wf>: jobs whose runner is not the pool or job-pod anchor, one a line (a literal label, a
# second definition of an anchor, a pasted expression); the rust job may carry RUST_RUNNER
# and the fast shards and queue-bin, whose upload they download, are GitHub-hosted by name (ar-11145)
off_pool() {
  runs_on "$1" | awk -v rust="$RUST_RUNNER" '$2 == "*pool" || $2 == "*job-pod" || $2 == "-" { next }
    $2 == "&pool" && !p++ { next } $2 == "&job-pod" && !j++ { next }
    $0 == "queue-bin ubuntu-24.04" || $0 == "fast ubuntu-24.04" || $0 == "lint ubuntu-24.04" { next }
    $1 == "rust" && substr($0, 6) == rust { next } { print $1 }'
}
