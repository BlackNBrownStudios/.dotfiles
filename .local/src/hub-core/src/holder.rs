//! What the machine holding the fleet lease publishes, read by the machines that do not: only the
//! holder's state files are current, and its agent-mqtt-publish sends the documents built from them
//! retained on `agents/<host>/summary/<name>`.

use serde_json::Value;

use crate::session_actions::{argv, Runner};

/// The holder's `hub bar --json`.
pub const BAR: &str = "bar";
/// The holder's `hub projects --json`.
pub const PROJECTS: &str = "projects";

/// How long a read listens once subscribed, and how long the whole read may take, connect
/// included: chain.sh's WAIT_SECS and its timeout (retained copies arrive with the subscribe, so
/// 1 s reads them all).
const WAIT_SECS: &str = "1";
const TIMEOUT_SECS: &str = "4";

/// The broker port when neither the env nor agent-mqtt.env names one.
const PORT: &str = "1883";

/// Whether another machine holds the lease. `fleet-lease held`: 0 this machine holds it, 1 another
/// does, 2 none known.
pub fn elsewhere(run: &dyn Runner) -> bool {
    matches!(run.output(&argv(&["fleet-lease", "held"])), Ok((1, _)))
}

/// The newest retained `agents/+/summary/<name>` on the broker `host:port`. Only the lease holder
/// sends it, but a former holder switched off keeps its retained copy, so the newest `as_of` wins
/// (chain.sh reads it the same way).
pub fn sent(run: &dyn Runner, broker: &str, name: &str) -> Result<Value, String> {
    let (host, port) = broker.rsplit_once(':').unwrap_or((broker, PORT));
    let topic = format!("agents/+/summary/{name}");
    // --retained-only ends the read once the retained copies arrive; -W bounds the listen, and
    // timeout a broker that never answers the connect.
    let argv = argv(&[
        "timeout",
        TIMEOUT_SECS,
        "mosquitto_sub",
        "-h",
        host,
        "-p",
        port,
        "-v",
        "-t",
        &topic,
        "--retained-only",
        "-W",
        WAIT_SECS,
    ]);
    // mosquitto_sub exits 27 when -W ends; timeout exits 127 when it cannot start mosquitto_sub.
    let (code, out) = run.output(&argv)?;
    newest(&out, name).ok_or_else(|| match code {
        0 | 27 => format!("no summary/{name} on {host}:{port}"),
        127 => "mosquitto_sub is not installed".to_string(),
        _ => format!("cannot reach the broker {host}:{port}"),
    })
}

/// The `name` document with the newest `as_of` among `mosquitto_sub -v` lines (`<topic> <payload>`).
fn newest(lines: &str, name: &str) -> Option<Value> {
    lines
        .lines()
        .filter_map(|l| {
            let (topic, body) = l.split_once(' ')?;
            let host = (topic.strip_prefix("agents/")?)
                .strip_suffix(name)?
                .strip_suffix("/summary/")?;
            if host.is_empty() || host.contains('/') {
                return None;
            }
            let doc: Value = serde_json::from_str(body).ok()?;
            (doc["as_of"].is_i64() && doc["errors"].is_array()).then_some(doc)
        })
        .max_by_key(|d| d["as_of"].as_i64())
}

/// The broker as `host:port`: `AGENT_MQTT_HOST`/`AGENT_MQTT_PORT`, else the lines of
/// `$AGENT_MQTT_CONF` (default `${XDG_CONFIG_HOME:-~/.config}/agent-mqtt.env`), as chain.sh reads it.
pub fn broker() -> Result<String, String> {
    let conf = std::env::var_os("AGENT_MQTT_CONF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .filter(|d| !d.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| agent_core::session::home().join(".config"))
                .join("agent-mqtt.env")
        });
    let text = std::fs::read_to_string(&conf).unwrap_or_default();
    broker_of(
        std::env::var("AGENT_MQTT_HOST").ok(),
        // set-by: dotfiles-private .config/agent-mqtt.env
        std::env::var("AGENT_MQTT_PORT").ok(),
        &text,
    )
    .ok_or_else(|| format!("no broker: set AGENT_MQTT_HOST in {}", conf.display()))
}

/// `host:port` from the env values, else from the conf text's `KEY=value` lines; port 1883 by default.
fn broker_of(host: Option<String>, port: Option<String>, conf: &str) -> Option<String> {
    let line = |k: &str| {
        conf.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(|v| v.trim().to_string())
    };
    let set = |v: Option<String>| v.filter(|v| !v.is_empty());
    let host = set(host).or_else(|| set(line("AGENT_MQTT_HOST")))?;
    let port = set(port)
        .or_else(|| set(line("AGENT_MQTT_PORT")))
        .unwrap_or_else(|| PORT.into());
    Some(format!("{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_broker_is_the_env_else_the_conf_lines_with_port_1883_by_default() {
        let conf = "# agent mqtt\nAGENT_MQTT_HOST=mosquitto.test\nAGENT_MQTT_PORT=31883\n";
        assert_eq!(
            broker_of(None, None, conf).as_deref(),
            Some("mosquitto.test:31883")
        );
        assert_eq!(
            broker_of(Some("env.test".into()), None, conf).as_deref(),
            Some("env.test:31883")
        );
        assert_eq!(
            broker_of(None, None, "AGENT_MQTT_HOST=m.test\n").as_deref(),
            Some("m.test:1883")
        );
        assert_eq!(broker_of(Some(String::new()), None, "").as_deref(), None);
    }
}
