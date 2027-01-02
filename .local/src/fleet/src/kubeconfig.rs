//! The kubeconfig this machine's fleet tools read home-k3s with: the one reader for
//! `fleet-node ready` (needs), `fleet-node drill failover`, `fleet-node kubeconfig` (the private
//! Sentinel loop) and `agent-web-record`. On a fleet worker it is the scoped account's (home-config's
//! fleet-worker role writes it and points the lane units at it; its grants are
//! apps/github-runner-exporter/fleet-read-rbac.yaml there), never an admin one; elsewhere it is
//! kubectl's own (`$KUBECONFIG`, else `~/.kube/config`).

use fleet_base::var_or;

/// The kubeconfig to read home-k3s with under `home`: `$FLEET_KUBECONFIG_SCOPED` (else
/// `~/.config/schedules-sync/kubeconfig`) when it is readable, else kubectl's own.
pub fn path(home: &str) -> String {
    let scoped = var_or(
        "FLEET_KUBECONFIG_SCOPED",
        &format!("{home}/.config/schedules-sync/kubeconfig"),
    );
    if std::fs::File::open(&scoped).is_ok() {
        return scoped;
    }
    var_or("KUBECONFIG", &format!("{home}/.kube/config"))
}
