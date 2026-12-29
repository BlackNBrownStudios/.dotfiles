//! Caller identity shared by queue admission and ask authorization.

use crate::json;
use std::process::{Command, Output, Stdio};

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
        #[cfg(test)]
        if let Some(r) = crate::test_util::calls::answer(
            "agent-panel",
            &crate::call::strs(&["caller", "--json"]),
        ) {
            return Caller::parse(&r.out);
        }
        let out = crate::output(
            Command::new("agent-panel")
                .args(["caller", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        // An `unknown` exits 3 and still says whether an agent is above the caller.
        out.map_or_else(|_| Caller::parse(""), |o| Caller::answer(&o))
    }

    fn answer(out: &Output) -> Caller {
        Caller::parse(&String::from_utf8_lossy(&out.stdout))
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

    #[test]
    fn an_unknown_caller_keeps_the_agent_above_it() {
        use std::os::unix::process::ExitStatusExt;
        let out = |json: &str| Output {
            status: std::process::ExitStatus::from_raw(3 << 8),
            stdout: json.into(),
            stderr: Vec::new(),
        };
        let c = Caller::answer(&out(r#"{"kind":"unknown","item":"","claude":true}"#));
        assert!(c.in_session() && !c.human());
        assert!(!Caller::answer(&out(r#"{"kind":"unknown","claude":false}"#)).in_session());
    }
}
