//! Caller identity shared by queue admission and ask authorization.

use fleet_base::json;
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
        let out = fleet_base::output(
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

    /// The item the caller works: its claude's, else `env_item`, as `who` falls back.
    pub fn works(&self, env_item: &str) -> String {
        Some(self.item.as_str())
            .filter(|i| !i.is_empty())
            .unwrap_or(env_item)
            .to_string()
    }

    /// No process tree to read (macOS) or no agent-panel: the caller may be a session.
    pub fn unknown(&self) -> bool {
        self.kind == "unknown"
    }

    /// The session behind this caller: its claude's session id, else that claude's item, else `session`,
    /// so a claude is never nobody. With no claude found, `env_session` then `env_item`: over ssh
    /// (`fleet-host-run`, ar-5070) and under a CLI that is no claude they are the only sign of a session.
    /// They only ever name a session, never clear one. Empty: no session.
    pub fn who(&self, env_session: &str, env_item: &str) -> String {
        let ids = if self.claude {
            [self.session.as_str(), self.item.as_str(), "session"]
        } else {
            [env_session, env_item, ""]
        };
        ids.into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string()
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
    fn who_is_the_claude_found_and_the_environment_only_with_none() {
        let who = |j: &str, s: &str, i: &str| Caller::parse(j).who(s, i);
        let own = r#"{"kind":"human","claude":true,"session":"s1","item":"x"}"#;
        assert_eq!(who(own, "", ""), "s1");
        assert_eq!(who(own, "other", "y"), "s1");
        let no_id = r#"{"kind":"session","claude":true,"item":"x"}"#;
        assert_eq!(who(no_id, "", ""), "x");
        assert_eq!(Caller::parse(no_id).works(""), "x");
        assert_eq!(Caller::parse(no_id).works("y"), "x");
        assert_eq!(Caller::parse("").works("y"), "y");
        assert_eq!(
            who(r#"{"kind":"machine","claude":true}"#, "", ""),
            "session"
        );
        // No claude above it: a terminal, a timer or a remote shell, which the forwarded ids name.
        for kind in ["human", "machine", "dispatch", "unknown"] {
            let j = format!(r#"{{"kind":"{kind}"}}"#);
            assert_eq!(who(&j, "", ""), "");
            assert_eq!(who(&j, "s2", "y"), "s2");
            assert_eq!(who(&j, "", "y"), "y");
            assert_eq!(Caller::parse(&j).unknown(), kind == "unknown");
        }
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
