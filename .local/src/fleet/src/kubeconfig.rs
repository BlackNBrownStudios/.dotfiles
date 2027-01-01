//! The kubeconfig this machine's fleet tools read home-k3s with: the one reader for
//! `fleet-node ready` (needs), `fleet-node drill failover` and `agent-web-record`. On a fleet worker it
//! is the scoped account's (home-config's fleet-worker role writes it and points the lane units at it;
//! its grants are apps/github-runner-exporter/fleet-read-rbac.yaml there), never an admin one;
//! elsewhere it is kubectl's own (`$KUBECONFIG`, else `~/.kube/config`).

use crate::var_or;

/// The scoped account's kubeconfig under `home`: `$FLEET_KUBECONFIG_SCOPED`, else
/// `~/.config/schedules-sync/kubeconfig`.
pub fn scoped(home: &str) -> String {
    var_or(
        "FLEET_KUBECONFIG_SCOPED",
        &format!("{home}/.config/schedules-sync/kubeconfig"),
    )
}

/// The kubeconfig to read home-k3s with: the scoped one when it is readable, else kubectl's own.
pub fn path(home: &str) -> String {
    let s = scoped(home);
    if std::fs::File::open(&s).is_ok() {
        s
    } else {
        var_or("KUBECONFIG", &format!("{home}/.kube/config"))
    }
}
