//! How a tool on this host opens agent-web's `/widget.json`: where the fleet's agent-web is and the
//! widget key as curl options. `key_args` is the Rust copy of `.local/lib/agent-web-key.sh`'s
//! `web_key`, which agent-mqtt-publish still sources; `base` is the only copy of `web_base`.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use fleet_base::env_set;
use fleet_store::hosts;

/// agent-web's own port (agent-web src/main.rs DEFAULT_ADDR).
pub const PORT: u16 = 8790; // mechanism: agent-web's own default address, a contract with its server
/// mechanism: seconds one widget read may take before it counts as failed
const WEB_TIMEOUT_S: &str = "20";

/// The fleet's agent-web, for a reader on any host: $AGENT_WEB_URL when set, else the fleet lease
/// holder's (its unit runs only there: ExecCondition fleet-lease), this host's loopback when it holds
/// the lease, another holder at its roster address; None when no holder or address is known.
pub fn base() -> Option<String> {
    if let Some(u) = env_set("AGENT_WEB_URL") {
        return Some(u);
    }
    let holder = hosts::lease_holder("fleet")?;
    if holder.is_empty() {
        return Some(format!("http://127.0.0.1:{PORT}"));
    }
    let roster = hosts::roster();
    let host = roster.iter().find(|h| h.str_at("name") == holder)?;
    let dest = host.str_at("dest");
    let addr = dest.rsplit_once('@').map_or(dest, |(_, a)| a);
    (!addr.is_empty()).then(|| format!("http://{addr}:{PORT}"))
}

/// The widget key file: `${XDG_CONFIG_HOME:-~/.config}/agent-web/widget.token`.
fn key_file() -> PathBuf {
    let config = env_set("XDG_CONFIG_HOME").map_or_else(
        || agent_core::session::home().join(".config"),
        PathBuf::from,
    );
    config.join("agent-web/widget.token")
}

/// The curl options that send the widget key as a bearer header, when the key file holds a key of
/// token characters (anything else, a newline inside it, would forge a second header). curl reads
/// the key from the file itself (`--variable`), so it is never in argv.
pub fn key_args() -> Option<Vec<String>> {
    let f = key_file();
    let key = std::fs::read_to_string(&f).ok()?;
    let key = key.trim_end_matches('\n');
    let tokenish = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    if key.is_empty() || !key.bytes().all(tokenish) {
        return None;
    }
    Some(vec![
        "--variable".into(),
        format!("key@{}", f.display()),
        "--expand-header".into(),
        "Authorization: Bearer {{key:trim}}".into(),
    ])
}

/// One `GET /widget.json?figures=true` from the fleet's agent-web; Err with no request sent when
/// there is no key or no agent-web known.
pub fn widget_figures() -> std::io::Result<Output> {
    let none = |why: &str| std::io::Error::new(std::io::ErrorKind::NotFound, why.to_string());
    let auth = key_args().ok_or_else(|| none("no widget key"))?;
    let base = base().ok_or_else(|| none("no agent-web known"))?;
    let mut c = Command::new("curl");
    c.args(["-sSf", "-m", WEB_TIMEOUT_S])
        .args(auth)
        .arg(format!("{base}/widget.json?figures=true"))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::output(&mut c)
}
