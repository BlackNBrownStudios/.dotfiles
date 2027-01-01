//! `agent-web-record`: point the agent-web Ingress at this machine by patching the Endpoints
//! `agents/agents` to this machine's LAN address. agent-web.service runs it after start, and only the
//! fleet lease's holder starts agent-web (fleet-lease), so the record follows the lease.
//!
//! The credential is the one the fleet's tools read the cluster with on this machine
//! ([`crate::kubeconfig::path`]): on a fleet worker the scoped account's, whose Role may patch this one
//! object (home-config apps/agents/record-rbac.yaml). `AGENT_WEB_KUBECONFIG` overrides it. Exit 0 when
//! the record names this machine after the call, 1 when it could not be read or set.

use crate::ask::sys::{run, Opt, Ran, EX_NO_RUN};
use crate::{agent_web, env_set, kubeconfig, said::say};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};

const TOOL: &str = "agent-web-record";
/// The one Endpoints object's namespace and name, and the kubectl prefix that names them.
const OBJ: &str = "-n agents";

pub fn cli(_args: &[String]) -> i32 {
    if let Err(why) = record() {
        say(TOOL, &why);
        return 1;
    }
    0
}

/// kubectl against `kcfg` with the words of `words` and then `last` (when not empty), stderr dropped.
fn kubectl(kcfg: &str, words: &str, last: &str) -> Ran {
    let mut w = vec!["kubectl", "--request-timeout=10s"];
    w.extend(words.split(' '));
    w.extend(Some(last).filter(|l| !l.is_empty()));
    let o = Opt {
        env: &[("KUBECONFIG", kcfg)],
        ..Opt::quiet()
    };
    run(&w, &o)
}

/// This machine's address on its route to the API server, so a machine with several interfaces names
/// the one the cluster reaches it on.
fn my_address(kcfg: &str) -> Result<String, String> {
    let view = kubectl(
        kcfg,
        "config view --minify -o",
        "jsonpath={.clusters[0].cluster.server}",
    );
    if view.code == EX_NO_RUN {
        return Err("kubectl is not installed, so the record is left as it is".into());
    }
    let server = view.out.trim().to_string();
    let rest = server.split_once("://").map_or(&*server, |(_, r)| r);
    let host = rest.split([':', '/']).next().unwrap_or_default();
    if host.is_empty() {
        return Err(format!("{kcfg} names no API server"));
    }
    let unknown =
        |why: &str| format!("{why} the API server {server}, so this machine's address is unknown");
    let api = host
        .parse::<Ipv4Addr>()
        .ok()
        .or_else(|| {
            (host, 0).to_socket_addrs().ok()?.find_map(|a| match a {
                SocketAddr::V4(v) => Some(*v.ip()),
                SocketAddr::V6(_) => None,
            })
        })
        .ok_or_else(|| unknown("cannot resolve"))?;
    let route = run(
        &["ip", "-4", "route", "get", &api.to_string()],
        &Opt::quiet(),
    );
    let mut words = route.out.split_whitespace().skip_while(|w| *w != "src");
    words
        .nth(1)
        .filter(|w| w.parse::<Ipv4Addr>().is_ok())
        .map(str::to_string)
        .ok_or_else(|| unknown("no route to"))
}

fn record() -> Result<(), String> {
    let home = agent_core::paths::home_or_empty_string();
    let kcfg = env_set("AGENT_WEB_KUBECONFIG").unwrap_or_else(|| kubeconfig::path(&home));
    if std::fs::File::open(kcfg.split(':').next().unwrap_or_default()).is_err() {
        return Err(format!(
            "no kubeconfig at {kcfg}, so the agents Endpoints still name where they did"
        ));
    }
    let ip = my_address(&kcfg)?;
    let get = format!("{OBJ} get endpoints agents -o");
    let now = kubectl(&kcfg, &get, "jsonpath={.subsets[*].addresses[*].ip}").out;
    let now = now.trim_end_matches('\n');
    if now == ip {
        return Ok(());
    }
    let port = env_set("AGENT_WEB_ADDR")
        .and_then(|a| a.rsplit(':').next().map(str::to_string))
        .unwrap_or_else(|| agent_web::PORT.to_string());
    let body = format!(
        r#"{{"subsets":[{{"addresses":[{{"ip":"{ip}"}}],"ports":[{{"name":"http","port":{port}}}]}}]}}"#
    );
    let set = kubectl(
        &kcfg,
        &format!("{OBJ} patch endpoints agents --type=merge -p"),
        &body,
    );
    if !set.ok() {
        return Err(format!(
            "the patch of endpoints agents/agents to {ip} was refused"
        ));
    }
    let was = if now.is_empty() { "none" } else { now };
    say(
        TOOL,
        &format!("the agents Endpoints now reach agent-web at {ip}:{port} (was {was})"),
    );
    Ok(())
}
