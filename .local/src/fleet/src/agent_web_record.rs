//! `agent-web-record`: point the agent-web Ingress at this machine by patching the Endpoints
//! `agents/agents` to this machine's LAN address. agent-web.service runs it after start, and only the
//! fleet lease's holder starts agent-web (fleet-lease), so the record follows the lease.
//!
//! The credential is the one the fleet's tools read the cluster with on this machine
//! ([`crate::kubeconfig::path`]): on a fleet worker the scoped account's, whose Role may patch this one
//! object (home-config apps/agents/record-rbac.yaml). `AGENT_WEB_KUBECONFIG` overrides it. Exit 0 when
//! the record names this machine after the call, 1 when it could not be read or set.

use crate::ask::sys::{run, Opt, EX_NO_RUN};
use crate::{agent_web, env_set, kubeconfig, said::say};
use std::net::ToSocketAddrs;

const TOOL: &str = "agent-web-record";
const NS: &str = "agents";
const NAME: &str = "agents";
/// mechanism: seconds kubectl may take on one call to the API server
const REQUEST_TIMEOUT: &str = "--request-timeout=10s";

pub fn cli(_args: &[String]) -> i32 {
    match record() {
        Ok(()) => 0,
        Err(why) => {
            say(TOOL, &why);
            1
        }
    }
}

fn record() -> Result<(), String> {
    let home = agent_core::paths::home_or_empty_string();
    let kcfg = env_set("AGENT_WEB_KUBECONFIG").unwrap_or_else(|| kubeconfig::path(&home));
    let first = kcfg.split(':').next().unwrap_or_default();
    if std::fs::File::open(first).is_err() {
        return Err(format!(
            "no kubeconfig at {kcfg}, so the agents Endpoints still name where they did"
        ));
    }
    let port = env_set("AGENT_WEB_ADDR")
        .and_then(|a| a.rsplit(':').next().map(str::to_string))
        .unwrap_or_else(|| agent_web::PORT.to_string());
    let k = |args: &[&str]| {
        let mut w = vec!["kubectl", REQUEST_TIMEOUT];
        w.extend_from_slice(args);
        run(
            &w,
            &Opt {
                quiet: true,
                env: &[("KUBECONFIG", kcfg.as_str())],
                ..Opt::default()
            },
        )
    };
    // This machine's address is the source of its route to the API server, so a machine with
    // several interfaces names the one the cluster reaches it on.
    let view = k(&[
        "config",
        "view",
        "--minify",
        "-o",
        "jsonpath={.clusters[0].cluster.server}",
    ]);
    if view.code == EX_NO_RUN {
        return Err("kubectl is not installed, so the record is left as it is".into());
    }
    let server = view.out;
    let host = api_host(server.trim());
    if host.is_empty() {
        return Err(format!("{kcfg} names no API server"));
    }
    let addr = resolve_v4(host).ok_or_else(|| {
        format!("cannot resolve the API server {server}, so this machine's address is unknown")
    })?;
    let route = run(&["ip", "-4", "route", "get", &addr], &Opt::quiet());
    let ip = route_src(&route.out).ok_or_else(|| {
        format!("no route to the API server {server}, so this machine's address is unknown")
    })?;
    let now = k(&[
        "-n",
        NS,
        "get",
        "endpoints",
        NAME,
        "-o",
        "jsonpath={.subsets[*].addresses[*].ip}",
    ])
    .out;
    let now = now.trim_end_matches('\n');
    if now == ip {
        return Ok(());
    }
    if !k(&[
        "-n",
        NS,
        "patch",
        "endpoints",
        NAME,
        "--type=merge",
        "-p",
        &patch(&ip, &port),
    ])
    .ok()
    {
        return Err(format!(
            "the patch of endpoints {NS}/{NAME} to {ip} was refused"
        ));
    }
    let was = if now.is_empty() { "none" } else { now };
    say(
        TOOL,
        &format!("the agents Endpoints now reach agent-web at {ip}:{port} (was {was})"),
    );
    Ok(())
}

/// The host of an API server URL: `https://10.20.0.10:6443/x` -> `10.20.0.10`.
fn api_host(server: &str) -> &str {
    let rest = server.split_once("://").map_or(server, |(_, r)| r);
    rest.split([':', '/']).next().unwrap_or_default()
}

/// `host` as a dotted IPv4 address: itself when it is one, else its first A record.
fn resolve_v4(host: &str) -> Option<String> {
    if !host.is_empty() && host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Some(host.to_string());
    }
    (host, 0)
        .to_socket_addrs()
        .ok()?
        .find(|a| a.is_ipv4())
        .map(|a| a.ip().to_string())
}

/// The `src` address of `ip -4 route get`'s line.
fn route_src(out: &str) -> Option<String> {
    let mut words = out.split_whitespace();
    words.find(|w| *w == "src")?;
    words
        .next()
        .filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .map(str::to_string)
}

fn patch(ip: &str, port: &str) -> String {
    format!(
        r#"{{"subsets":[{{"addresses":[{{"ip":"{ip}"}}],"ports":[{{"name":"http","port":{port}}}]}}]}}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_host_is_the_server_urls() {
        assert_eq!(api_host("https://10.20.0.10:6443"), "10.20.0.10");
        assert_eq!(api_host("https://k3s.lan/x"), "k3s.lan");
        assert_eq!(api_host(""), "");
    }

    #[test]
    fn a_literal_address_needs_no_lookup() {
        assert_eq!(resolve_v4("10.20.0.10").as_deref(), Some("10.20.0.10"));
        assert_eq!(resolve_v4(""), None);
    }

    #[test]
    fn the_route_names_its_source_address() {
        let l = "10.20.0.10 dev eth0 src 10.20.0.7 uid 1000\n    cache";
        assert_eq!(route_src(l).as_deref(), Some("10.20.0.7"));
        assert_eq!(route_src("RTNETLINK answers: Network is unreachable"), None);
    }

    #[test]
    fn the_patch_is_the_one_record_kubectl_merges() {
        assert_eq!(
            patch("10.20.0.7", "8790"),
            r#"{"subsets":[{"addresses":[{"ip":"10.20.0.7"}],"ports":[{"name":"http","port":8790}]}]}"#
        );
    }
}
