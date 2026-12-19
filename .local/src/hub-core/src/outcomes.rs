//! One session's card and the sessions each skill ran in. `agentctl-session-outcomes` owns the
//! outcome rows, the friction score and its words (`~/.config/agentctl/DREAMING.md`, "Session
//! outcomes"), so this module never opens `~/.agent/outcomes`: it runs `card` and `ran` through a
//! `Runner`. The week's sessions worst first are that CLI's `worst`, which the hub does not draw.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::session_actions::{argv, Runner};
use crate::text::cap;

/// The CLI this module reads and writes through.
const CLI: &str = "agentctl-session-outcomes";

/// One session that ran a skill: its outcome row's identity and the skill's calls in it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ran {
    pub skill: String,
    pub calls: u64,
    pub session_id: String,
    pub project: String,
    #[serde(deserialize_with = "crate::display::read::name_opt")]
    pub title: Option<crate::display::Shown>,
    pub updated: Option<String>,
}

/// Each skill's newest `top` sessions over `days`, by skill, newest first
/// (`agentctl-session-outcomes ran`). A line that is not a row is skipped.
pub fn ran(
    runner: &dyn Runner,
    days: usize,
    top: usize,
) -> Result<BTreeMap<String, Vec<Ran>>, String> {
    let (days, top) = (days.to_string(), top.to_string());
    let out = runner.run(&argv(&[CLI, "ran", "--days", &days, "-n", &top]))?;
    let mut by: BTreeMap<String, Vec<Ran>> = BTreeMap::new();
    for r in out
        .lines()
        .filter_map(|l| serde_json::from_str::<Ran>(l).ok())
        .filter(|r| !r.skill.is_empty() && !r.session_id.is_empty())
    {
        by.entry(r.skill.clone()).or_default().push(r);
    }
    Ok(by)
}

/// One session's card as `agentctl-session-outcomes card` words it. The id is checked first, so
/// nothing but a session id reaches the command line.
pub fn card(runner: &dyn Runner, session_id: &str) -> Result<String, String> {
    let ok = session_id.len() >= 8
        && session_id.len() <= 64
        && session_id
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-');
    if !ok {
        return Err(format!("not a session id: {}", cap(session_id, 40)));
    }
    runner.run(&argv(&[CLI, "card", session_id]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        out: &'static str,
        calls: RefCell<Vec<String>>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.join(" "));
            Ok(self.out.into())
        }
    }

    #[test]
    fn ran_groups_each_skills_sessions_in_the_order_the_command_gave_them() {
        let fake = Fake {
            out: concat!(
                r#"{"skill":"a","calls":2,"session_id":"s2","project":"p","title":"t","updated":"u"}"#,
                "\n",
                r#"{"skill":"a","calls":1,"session_id":"s1","project":"p","title":null,"updated":null}"#,
                "\n",
                r#"{"skill":"b","calls":1,"session_id":"s3","project":"q"}"#,
                "\nnot json\n",
                r#"{"skill":"","session_id":"s4"}"#,
                "\n",
            ),
            ..Fake::default()
        };
        let by = ran(&fake, 30, 10).unwrap();
        assert_eq!(
            fake.calls.borrow()[0],
            "agentctl-session-outcomes ran --days 30 -n 10"
        );
        assert_eq!(by.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(by["a"][0].session_id, "s2");
        assert_eq!(by["a"][1].session_id, "s1");
        assert_eq!(by["a"][1].title, None);
    }

    #[test]
    fn card_passes_only_a_session_id() {
        let fake = Fake {
            out: "card text",
            ..Fake::default()
        };
        assert_eq!(card(&fake, "6f296b73").unwrap(), "card text");
        assert_eq!(
            fake.calls.borrow()[0],
            "agentctl-session-outcomes card 6f296b73"
        );
        for bad in ["6f29", "--json", "6f296b73; rm -rf /", "../../etc/passwd"] {
            assert!(card(&fake, bad).is_err(), "{bad}");
        }
        assert_eq!(fake.calls.borrow().len(), 1, "a refused id runs nothing");
    }
}
