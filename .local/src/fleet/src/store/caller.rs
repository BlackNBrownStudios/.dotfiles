//! Caller identity shared by queue admission and ask authorization.

use fleet_base::json;
use std::process::{Command, Stdio};

/// The caller as `agent-panel caller --json` derives it (agent-core caller.rs): the process's
/// cgroup, its claude ancestor and the fleet tool above it, never a variable a caller sets. With no
/// agent-panel or no answer the kind is `unknown`, which no test below reads as the human.
pub struct Caller {
    pub kind: String,
    pub item: String,
    pub session: String,
    pub claude: bool,
    /// The claude is headless (`claude -p`): no human sits at it.
    pub headless: bool,
    /// The fleet tool between the caller and its claude (fleet-dispatch, agent-land), else empty.
    pub tool: String,
}

impl Caller {
    pub fn load() -> Caller {
        let out = fleet_base::output(
            Command::new("agent-panel")
                .args(["caller", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        let text = out
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        Caller::parse(&text)
    }

    pub fn parse(out: &str) -> Caller {
        let v = json::parse(out.trim()).unwrap_or(json::Value::Null);
        let s = |k: &str| v.at(k).as_str().unwrap_or("").to_string();
        let kind = Some(s("kind"))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "unknown".into());
        Caller {
            kind,
            item: s("item"),
            session: s("session"),
            claude: matches!(v.get("claude"), Some(json::Value::Bool(true))),
            headless: matches!(v.get("headless"), Some(json::Value::Bool(true))),
            tool: s("tool"),
        }
    }

    pub fn human(&self) -> bool {
        self.kind == "human"
    }

    /// Some Claude session runs this, the human's own or an agent's, or the caller works a queue item.
    pub fn in_session(&self) -> bool {
        self.claude || !self.item.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_reads_its_kind_and_session_and_unknown_without_one() {
        let c = Caller::parse(r#"{"kind":"human","session":"s1","claude":true,"item":""}"#);
        assert!(c.human() && c.in_session());
        assert_eq!(c.session, "s1");
        let none = Caller::parse("");
        assert_eq!(none.kind, "unknown");
        assert!(!none.in_session());
        assert!(Caller::parse(r#"{"kind":"session","item":"x-p1"}"#).in_session());
    }
}
