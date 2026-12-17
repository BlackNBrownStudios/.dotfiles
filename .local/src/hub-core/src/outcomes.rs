//! The sessions ranked by friction and one session's card, for the "Ranked sessions" fold at the
//! bottom of Sessions on both surfaces. `agentctl-session-outcomes` owns the outcome rows, the
//! friction score and its words (`~/.config/agentctl/DREAMING.md`, "Session outcomes"), so this
//! module never opens `~/.agent/outcomes`: it runs `worst --json`, `card` and `ran` through a
//! `Runner`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session_actions::{argv, Runner};
use crate::table::{Row, Val};
use crate::text::{cap, headline, TITLE_MAX};

/// The window and the list's length: a week, the twenty to look at first.
pub const DAYS: u32 = 7;
pub const TOP: u32 = 20;

/// One ranked session: the outcome row's fields the list shows. The card has the rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ranked {
    pub session_id: String,
    pub project: String,
    #[serde(deserialize_with = "crate::display::read::first_line")]
    pub title: crate::display::Shown,
    pub updated: String,
    pub friction: i64,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub why: crate::display::Shown,
    pub cost_usd: Option<f64>,
    pub duration_s: Option<f64>,
    /// None when the session's transcript was pruned and nothing else names its PRs: unknown, not 0.
    pub prs_merged: Option<i64>,
    pub prs_open: Option<i64>,
    pub prs_closed_unmerged: Option<i64>,
}

impl Ranked {
    /// The row as the TUI prints it: friction, id, project, wall time, cost, PRs, then why.
    pub fn line(&self) -> String {
        let wall = agent_core::fmt::dur_min(self.duration_s.map(|s| (s / 60.0) as i64));
        let cost = self.cost_usd.map_or("-".into(), |c| format!("${c:.2}"));
        let prs = match (self.prs_merged, self.prs_open, self.prs_closed_unmerged) {
            (Some(m), Some(o), Some(c)) => format!("{m}/{}", m + o + c),
            _ => "?".into(),
        };
        format!(
            "{:>3}  {}  {:<12} {:>6} {:>8}  {} PRs  {}  {}",
            self.friction,
            self.session_id.get(..8).unwrap_or(&self.session_id),
            cap(&self.project, 12),
            wall,
            cost,
            prs,
            cap(&headline(self.title.full()).0, TITLE_MAX),
            self.why.full(),
        )
    }
}

/// Log's Ranked sessions is a table on the shared table (docs/dashboards.md rule 7): the list is
/// the week's worst first, so the table opens in the reader's order and a header re-sorts it. A
/// bare word searches the title, the session id, the project and why.
impl Row for Ranked {
    const COLUMNS: &'static [&'static str] = &[
        "friction", "session", "project", "wall", "cost", "prs", "why",
    ];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["project"];
    const LEAD: &'static str = "session";
    const GLANCE: &'static [&'static str] = &["friction", "cost", "why"];

    fn val(&self, col: &str) -> Val {
        match col {
            "friction" => Val::Num(self.friction as f64),
            "session" => Val::word(self.title.full()),
            "project" => Val::word(&self.project),
            "wall" => self.duration_s.into(),
            "cost" => self.cost_usd.into(),
            // Merged PRs, the number the cell leads with; None is unknown, not 0.
            "prs" => self.prs_merged.map(|n| n as f64).into(),
            "why" => Val::word(self.why.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, _: &str) -> bool {
        true
    }

    fn text(&self) -> String {
        [
            self.title.full(),
            self.session_id.as_str(),
            self.project.as_str(),
            self.why.full(),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// The CLI this module reads and writes through.
const CLI: &str = "agentctl-session-outcomes";

/// The sessions with friction in the last `DAYS`, worst first, at most `TOP`. A line that is not
/// a row is skipped.
pub fn ranked(runner: &dyn Runner) -> Result<Vec<Ranked>, String> {
    let (days, top) = (DAYS.to_string(), TOP.to_string());
    let out = runner.run(&argv(&[
        CLI, "worst", "--json", "--days", &days, "-n", &top,
    ]))?;
    Ok(out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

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

    const WORST: &str = concat!(
        r#"{"session_id":"6f296b73-b7a5-4f30-8046-5d583d1f7c61","project":"dotfiles","title":"fix the gate\nthe pasted log under it","friction":11,"why":"2 x 1 closed unmerged + 9 nudges","cost_usd":41.2,"duration_s":22200,"prs_merged":24,"prs_open":0,"prs_closed_unmerged":1,"activity":{"tool_calls":3}}"#,
        "\n",
        "not json\n",
        r#"{"session_id":"aa","friction":1}"#,
        "\n",
    );

    #[test]
    fn ranked_runs_worst_and_types_each_row() {
        let fake = Fake {
            out: WORST,
            ..Fake::default()
        };
        let rows = ranked(&fake).unwrap();
        assert_eq!(
            fake.calls.borrow()[0],
            "agentctl-session-outcomes worst --json --days 7 -n 20"
        );
        assert_eq!(rows.len(), 2, "the line that is not JSON is skipped");
        assert_eq!(rows[1].cost_usd, None);
        assert!(rows[1].line().contains(" ? PRs "), "{}", rows[1].line());
        assert_eq!(
            rows[0].line(),
            " 11  6f296b73  dotfiles      6h10m   $41.20  24/25 PRs  fix the gate  2 x 1 closed unmerged + 9 nudges"
        );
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

    fn ranked_rows() -> Vec<Ranked> {
        ranked(&Fake {
            out: concat!(
                r#"{"session_id":"6f296b73-b7a5","project":"dotfiles","title":"fix the gate","friction":11,"why":"9 nudges","cost_usd":41.2,"duration_s":22200,"prs_merged":24,"prs_open":0,"prs_closed_unmerged":1}"#,
                "\n",
                r#"{"session_id":"aa11bb22-cc","project":"hub","title":"tidy the hub","friction":3,"why":"1 denied","prs_merged":0,"prs_open":0,"prs_closed_unmerged":0}"#,
                "\n",
                r#"{"session_id":"cc33dd44-ee","project":"dotfiles","title":"split the table","friction":7,"why":"2 reverts","cost_usd":5.0,"duration_s":600}"#,
                "\n",
            ),
            ..Fake::default()
        })
        .unwrap()
    }

    fn kept(q: &str, sort: &str) -> Vec<String> {
        use crate::table::View;
        let rows = ranked_rows();
        let (shown, _) = View::new::<Ranked>(q, "", sort, "").summary(&rows);
        shown
            .iter()
            .map(|r| format!("{}:{}", r.project, &r.session_id[..2]))
            .collect()
    }

    #[test]
    fn a_bare_word_finds_a_session_by_its_title_id_or_why() {
        assert_eq!(kept("gate", ""), ["dotfiles:6f"]);
        assert_eq!(kept("cc33", ""), ["dotfiles:cc"]);
        assert_eq!(kept("denied", ""), ["hub:aa"]);
    }

    #[test]
    fn a_project_term_keeps_only_its_sessions_and_the_reader_s_order_holds() {
        assert_eq!(kept("project:dotfiles", ""), ["dotfiles:6f", "dotfiles:cc"]);
        assert_eq!(kept("", "").len(), 3);
    }

    #[test]
    fn friction_sorts_as_a_number_and_an_unknown_cost_sorts_last() {
        // Descending is the default direction of a header click.
        assert_eq!(
            kept("", "friction"),
            ["dotfiles:6f", "dotfiles:cc", "hub:aa"]
        );
        assert_eq!(kept("", "cost")[2], "hub:aa");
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
