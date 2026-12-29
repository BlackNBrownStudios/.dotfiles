# shellcheck shell=bash disable=SC2034  # PROM_URL and W are for the scripts that source this
# prom.sh - the one bash Prometheus reader, for the waybar load, health and trader chips
# (.config/waybar/load.sh, health.sh, trader.sh) and the fleet scripts. Its functions are
# wrappers over `agent-core prom <verb>` (agent_core::prom, .local/src/agent-core/src/prom.rs),
# the reader hub-core and the shepherd call in process; tests/unit/prom_lib.bats holds them to it.
#
# All of them draw the cc:* recording rules and runner-exporter series (home-config
# apps/monitoring/prometheus-rules-command-center.yaml, apps/github-runner-exporter), so
# sharing the reader keeps them from disagreeing about how a query is made or a wait is
# written. The exporter calls GitHub with its own token, so none of this spends the user's
# `gh` API budget.
#
# Endpoints stay out of this public repo. Set them in ~/.config/command-center/env (stowed
# from the private overlay):
#   CC_PROM_URL=https://prometheus.your.lan
#   CC_GRAFANA_URL=https://grafana.your.lan/d/kb-ci-runners   a dashboard link; the boards link from its base
#   CC_VM_URL=https://vm.your.tailnet                          VictoriaMetrics for reads over days (vm_q)

# shellcheck source=/dev/null
[ -r "$HOME/.config/command-center/env" ] && . "$HOME/.config/command-center/env"
PROM_URL="${CC_PROM_URL:-https://prometheus.example.com}"

# Scrape-target labels, stripped so two exporter pods during a rollout read as one row.
W='max without (instance, pod, job, namespace, service, endpoint, container)'

# The agent-core beside this lib (its checkout's .local/bin link to the release build), never PATH's,
# so a bar module or unit whose PATH lacks ~/.local/bin still reads, and a worktree reads its own
# build. Found once at source time: zsh has no BASH_SOURCE, and a sourced file's $0 is its path there.
_PROM_CORE="$(readlink -f "${BASH_SOURCE[0]:-$0}")"
_PROM_CORE="${_PROM_CORE%/*/*}/bin/agent-core"

# _prom_core <verb> <args...>: `agent-core prom <verb>` on this shell's endpoints (the env file above
# sets them as shell variables, so they are handed over), rc 127 with the build command when it is
# not built: never a silent fallback.
_prom_core() {
  [ -x "$_PROM_CORE" ] || {
    echo "prom.sh: $_PROM_CORE is not built; build it: cargo build --release --manifest-path ${_PROM_CORE%/*/*}/src/fleet/Cargo.toml --bin agent-core" >&2
    return 127
  }
  CC_PROM_URL="$PROM_URL" CC_VM_URL="${CC_VM_URL:-}" PROM_TIMEOUT="${PROM_TIMEOUT:-}" "$_PROM_CORE" prom "$@"
}

# prom_label_re <json array> -> its values as one PromQL `=~` alternation, each cut to [A-Za-z0-9_-] so
# config text cannot break out of the matcher; nothing for a malformed array.
prom_label_re() { _prom_core label-re "$1"; }

# prom_q <promql> [epoch] -> an instant query's JSON, or rc 1 when it did not answer success.
# PROM_TIMEOUT: the board waits 10s; a bar module sets less, so a dead endpoint cannot stall the bar.
prom_q() { _prom_core q "$@"; }

# vm_q <promql> [epoch] -> an instant query's JSON from VictoriaMetrics (CC_VM_URL), which holds every
# remote-written series for 2y where Prometheus keeps about 52 h; rc 1 with none set.
vm_q() { _prom_core vm "$@"; }

# prom_range <promql> <start> <end> <step> -> a range query's JSON (epochs, step in seconds).
prom_range() { _prom_core range "$@"; }

# prom_dur <seconds> -> 45s, 36m, 2h28m, 3d4h; - for anything that is not a number.
prom_dur() { _prom_core dur "$1"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
