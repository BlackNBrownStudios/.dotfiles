//! What the fleet pays this month, in cash, from `agent-usage budget`'s file in the synced agent
//! store (the fleet-budget runner writes it every 30 minutes on the tools lease holder). Costs' Budget inner tab is the one place in the
//! hub that shows a cash dollar; every other figure on Costs is list price. The rows and their words
//! are built here once, so the hub TUI and agent-web only draw them (dashboards rule 8).
//!
//! What needs a look is the file's own `needs` (the reasons `agent-usage budget check`, the
//! `fleet-budget-pace` watch, trips on), then any line not `ok` that those do not name (a reader
//! that failed less than a day ago), then the file's age. A bill someone else pays (`paid_by`, the
//! Lazer pool) is not our cash, so it is no bill here and needs no look here; Limits shows it.

use crate::display::Shown;
use crate::table::{Keys, Row, Summary, Val};
use serde::{Deserialize, Serialize};
use std::path::Path;

use agent_core::fmt::usd_est;

/// The schema `agent-usage budget --json` writes; another one is read as nothing.
const SCHEMA: u32 = 2;

pub const FOOT: &str = "Cash: what we pay, not list price. A subscription is its flat fee, paid whole; a metered bill is read from the system that bills it. The split shares each fee by its account's list-price work this month; what no project or lane carries is unattributed.";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Total {
    spent: f64,
    projected: f64,
    caps: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Line {
    name: String,
    kind: String,
    paid_by: Option<String>,
    /// Where a metered bill's cash goes (`ci`, `infra`); a subscription has none.
    lane: Option<String>,
    cap: Option<f64>,
    spent: Option<f64>,
    projected: Option<f64>,
    list_usd: Option<f64>,
    status: String,
    note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Cut {
    name: String,
    usd: f64,
}

/// `budget.json`, as far as the tab reads it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct File {
    schema: u32,
    month: String,
    pub as_of_epoch: i64,
    day: u32,
    days: u32,
    total: Total,
    partial: Vec<String>,
    needs: Vec<String>,
    by_project: Vec<Cut>,
    by_lane: Vec<Cut>,
    lines: Vec<Line>,
}

/// The file, or why there is none to show.
pub fn load(path: &Path) -> Result<File, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let f: File = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if f.schema != SCHEMA {
        return Err(format!(
            "{} is schema {}, not {SCHEMA}: an older agent-usage budget wrote it",
            path.display(),
            f.schema
        ));
    }
    Ok(f)
}

/// One bill. Money columns are "-" when the bill has no such figure (no cap, or unread).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bill {
    /// The account the bill reads (`alt`, `aws`), its conf name.
    #[serde(rename = "name")]
    pub account: String,
    /// Its group's heading (`Agents`, `CI`, `Infra`), a column of the web's one bills table.
    #[serde(deserialize_with = "crate::display::read::name")]
    pub group: Shown,
    pub kind: String,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub cap: Shown,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub spent: Shown,
    /// The month's estimate: the fee, the bill's pace, or AWS's own forecast.
    pub month: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub note: crate::display::Shown,
    /// `ok`, `over`, `unread` or `unpriced`; a surface draws anything but `ok` amber.
    pub status: String,
}

/// What the bills pay for: the agents (the plans and the gateway), CI, infra. A metered bill's
/// group is its conf's `lane=`; a subscription or the gateway pays for agent work.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    /// The heading both surfaces print: `Agents`, `CI`, `Infra`.
    #[serde(deserialize_with = "crate::display::read::name")]
    pub name: Shown,
    /// Our cash in the group, so far and by month end.
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub spent: Shown,
    pub month: String,
    /// Its bills, what needs a look first, then the metered bills by their month, then the fees.
    pub bills: Vec<Bill>,
}

/// The groups in reading order and their headings; any other lane follows under its own name.
const GROUPS: &[(&str, &str)] = &[("agents", "Agents"), ("ci", "CI"), ("infra", "Infra")];

fn group_of(l: &Line) -> String {
    l.lane.clone().unwrap_or_else(|| "agents".into())
}

/// One project or lane of the split.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Share {
    /// The project (or lane) the cash went to.
    #[serde(rename = "name")]
    pub project: String,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub usd: Shown,
}

/// The block both surfaces draw. `why` is set when there is nothing to show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub why: Option<Shown>,
    /// "Nov, day 11 of 30".
    pub month: String,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub spent: Shown,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub projected: Shown,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub caps: Shown,
    /// Bills of ours not in the totals (unread, unpriced): the totals are partial.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub partial: Vec<Shown>,
    pub as_of: Option<i64>,
    pub stale: bool,
    /// What needs a look, one line each, worst first. Empty when all is well.
    #[serde(deserialize_with = "crate::display::read::nexts")]
    pub needs: Vec<Shown>,
    pub groups: Vec<Group>,
    /// The web's bills table: every group's bills in reading order under one view (`view`), and
    /// its summary. Empty until a surface asks for a view, and sent even then, so a view that
    /// keeps no bill still has its list; the TUI draws `groups`.
    pub rows: Vec<Bill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
    pub by_project: Vec<Share>,
    /// The split's lanes under their group, worded once: `Agents: queue $175`, `interactive $171`,
    /// `CI: ci $141`. A lane no group is named for is agent work.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub by_lane: Vec<Shown>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub foot: Shown,
}

impl Budget {
    /// Whether the Budget inner tab carries a count: something needs a look, or nothing was read.
    pub fn flagged(&self) -> bool {
        self.why.is_some() || !self.needs.is_empty()
    }

    /// The bills as one table under `k`, `per` a page: each group keeps its heading and totals,
    /// and its bills move into `rows`, so they are sent once.
    pub fn view(&mut self, k: Keys, per: usize) {
        if self.why.is_some() {
            return;
        }
        let all: Vec<Bill> = self
            .groups
            .iter_mut()
            .flat_map(|g| std::mem::take(&mut g.bills))
            .collect();
        let (rows, table) = k.cut(&all, per);
        self.rows = rows;
        self.table = Some(table);
    }
}

/// A bill's state is its status; a bill off `ok` is what needs a look.
impl Row for Bill {
    const COLUMNS: &'static [&'static str] =
        &["bill", "group", "kind", "cap", "spent", "month", "note"];
    const STATES: &'static [&'static str] = &["all", "ok", "over", "unread", "unpriced"];
    const FACETS: &'static [&'static str] = &["group", "kind"];
    const KEY: &'static [&'static str] = &["kind", "bill"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "bill";
    const GLANCE: &'static [&'static str] = &["spent", "month"];

    fn val(&self, col: &str) -> Val {
        match col {
            "bill" => Val::word(&self.account),
            "group" => Val::word(self.group.text()),
            "kind" => Val::word(&self.kind),
            "cap" => Val::word(self.cap.text()),
            "spent" => Val::word(self.spent.text()),
            "month" => Val::word(&self.month),
            "note" => Val::word(self.note.full()),
            _ => Val::None,
        }
    }
    fn in_state(&self, state: &str) -> bool {
        self.status == state
    }
    /// The money columns sort by their dollars, not their words.
    fn rank(&self, col: &str) -> Val {
        match col {
            "cap" => Val::figure(self.cap.text()),
            "spent" => Val::figure(self.spent.text()),
            "month" => Val::figure(&self.month),
            _ => self.val(col),
        }
    }
}

fn note(l: &Line) -> String {
    let mut parts: Vec<String> = vec![];
    if l.status != "ok" {
        parts.push(l.status.clone());
    }
    match (l.list_usd, l.cap) {
        (Some(list), Some(fee)) if fee > 0.0 => {
            parts.push(format!("{} list work ({:.0}x)", usd_est(list), list / fee))
        }
        (Some(list), _) => parts.push(format!("{} list work", usd_est(list))),
        _ => {}
    }
    if !l.note.is_empty() {
        parts.push(l.note.clone());
    }
    parts.join(", ")
}

fn shares(cuts: &[Cut]) -> Vec<Share> {
    cuts.iter()
        .map(|c| Share {
            project: c.name.clone(),
            usd: Shown::chip(&usd_est(c.usd)),
        })
        .collect()
}

/// Adds each line off `ok` that the file's reasons do not name: a reader that failed under a day
/// ago (the watch waits a day; the tab says it now).
fn say_unnamed(needs: &mut Vec<String>, lines: &[&Line]) {
    for l in lines.iter().filter(|l| l.status != "ok") {
        let named = needs
            .iter()
            .any(|n| n.split_whitespace().next() == Some(l.name.as_str()));
        if named {
            continue;
        }
        let mut s = format!("{} {}", l.name, l.status);
        if l.status == "over" {
            if let (Some(cap), Some(spent)) = (l.cap, l.spent) {
                s = format!(
                    "{} over its {} cap ({})",
                    l.name,
                    usd_est(cap),
                    usd_est(spent)
                );
            }
        } else if !l.note.is_empty() {
            s = format!("{s}: {}", l.note);
        }
        needs.push(s);
    }
}

/// The block from the file.
pub fn build(f: &File, now: i64) -> Budget {
    let stale = now - f.as_of_epoch > crate::fleet_cost::STALE_SECS;
    let mut needs = f.needs.clone();
    let lines: Vec<&Line> = f.lines.iter().filter(|l| l.paid_by.is_none()).collect();
    say_unnamed(&mut needs, &lines);
    if stale {
        needs.insert(
            0,
            format!(
                "stale: the fleet-budget runner last wrote it {}h ago",
                (now - f.as_of_epoch) / 3600
            ),
        );
    }
    // GROUPS' order, then any other lane a bill names, by name.
    let mut others: Vec<String> = lines
        .iter()
        .map(|l| group_of(l))
        .filter(|g| !GROUPS.iter().any(|(id, _)| id == g))
        .collect();
    others.sort();
    others.dedup();
    let ids: Vec<String> = GROUPS
        .iter()
        .map(|(id, _)| id.to_string())
        .chain(others)
        .collect();
    let mut by_lane = vec![];
    for id in &ids {
        let in_group = |c: &&Cut| &c.name == id || (id == "agents" && !ids.contains(&c.name));
        for (i, c) in f.by_lane.iter().filter(in_group).enumerate() {
            let lead = if i == 0 {
                format!("{}: ", group_name(id))
            } else {
                String::new()
            };
            by_lane.push(Shown::note(&format!("{lead}{} {}", c.name, usd_est(c.usd))));
        }
    }
    let groups: Vec<Group> = ids
        .iter()
        .cloned()
        .filter_map(|id| {
            let mut lines: Vec<&Line> = lines
                .iter()
                .copied()
                .filter(|l| group_of(l) == id)
                .collect();
            if lines.is_empty() {
                return None;
            }
            lines.sort_by(|a, b| {
                let rank = |l: &Line| (l.status == "ok", l.kind == "subscription");
                rank(a).cmp(&rank(b)).then_with(|| {
                    b.projected
                        .unwrap_or(-1.0)
                        .total_cmp(&a.projected.unwrap_or(-1.0))
                })
            });
            let name = Shown::name(&group_name(&id));
            Some(Group {
                spent: usd_chip(sum(lines.iter().filter_map(|l| l.spent))),
                month: sum(lines.iter().filter_map(|l| l.projected))
                    .map_or("-".into(), |m| format!("~{}", usd_est(m))),
                bills: lines.into_iter().map(|l| bill(l, &name)).collect(),
                id,
                name,
            })
        })
        .collect();
    let t = &f.total;
    Budget {
        why: None,
        month: format!(
            "{}, day {} of {}",
            crate::spend_history::month_name(&f.month),
            f.day,
            f.days
        ),
        spent: Shown::chip(&usd_est(t.spent)),
        projected: Shown::chip(&format!("~{}", usd_est(t.projected))),
        caps: Shown::chip(&usd_est(t.caps)),
        partial: Shown::notes(&f.partial),
        as_of: Some(f.as_of_epoch),
        stale,
        needs: needs.iter().map(|n| Shown::next(n)).collect(),
        groups,
        by_project: shares(&f.by_project),
        by_lane,
        foot: Shown::note(FOOT),
        ..Budget::default()
    }
}

/// A group's display name, its id when it is not one of [`GROUPS`].
fn group_name(id: &str) -> String {
    GROUPS
        .iter()
        .find(|(g, _)| *g == id)
        .map_or(id.to_string(), |(_, n)| n.to_string())
}

/// The sum of the figures read, None when none was: an unread bill is unknown, never $0.
fn sum(figures: impl Iterator<Item = f64>) -> Option<f64> {
    figures.reduce(|a, b| a + b)
}

/// A dollar figure as a chip, `-` when none was read.
fn usd_chip(v: Option<f64>) -> Shown {
    Shown::chip(&v.map_or("-".into(), usd_est))
}

fn bill(l: &Line, group: &Shown) -> Bill {
    Bill {
        account: l.name.clone(),
        group: group.clone(),
        kind: l.kind.clone(),
        cap: usd_chip(l.cap),
        spent: usd_chip(l.spent),
        month: l.projected.map_or("-".into(), usd_est),
        note: Shown::note(&note(l)),
        status: l.status.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn file(needs: &[&str]) -> File {
        serde_json::from_value(serde_json::json!({
            "schema": 2, "month": "2026-11", "as_of_epoch": NOW - 600, "day": 11, "days": 30,
            "total": {"spent": 838.3, "projected": 1303.52, "caps": 1445.0},
            "partial": [], "needs": needs,
            "by_project": [{"name": "unity-core-playground", "usd": 334.31}, {"name": "unattributed", "usd": 91.18}],
            "by_lane": [{"name": "queue", "usd": 175.02}, {"name": "ci", "usd": 140.84}, {"name": "infra", "usd": 77.71}],
            "lines": [
                {"name": "alt", "kind": "subscription", "cap": 200.0, "spent": 200.0, "projected": 200.0,
                 "list_usd": 4663.51, "status": "ok", "note": ""},
                {"name": "lazer", "kind": "litellm", "paid_by": "lazer", "cap": 50.0, "spent": 228.12,
                 "projected": 228.12, "status": "over", "note": "past its $50 cap"},
                {"name": "do", "kind": "digitalocean", "lane": "infra", "spent": 77.71, "projected": 224.0, "status": "ok", "note": ""},
                {"name": "aws", "kind": "aws", "lane": "ci", "cap": 600.0, "spent": 112.95, "projected": 379.86,
                 "status": "ok", "note": "AWS's own forecast"},
                {"name": "github", "kind": "github", "lane": "ci", "status": "unread", "note": "gh: no answer"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn the_head_is_the_month_and_its_cash_and_the_bills_lead_with_what_needs_a_look() {
        let b = build(&file(&[]), NOW);
        assert_eq!(b.month, "Nov, day 11 of 30");
        assert_eq!(
            (b.spent.text(), b.projected.text(), b.caps.text()),
            ("$838", "~$1,304", "$1,445")
        );
        assert!(!b.stale);
        let bills: Vec<&Bill> = b.groups.iter().flat_map(|g| &g.bills).collect();
        let names: Vec<&str> = bills.iter().map(|x| x.account.as_str()).collect();
        // by group (agents, CI, infra); inside one, off ok first, then metered by month, then the fees;
        // lazer is paid by lazer, so it is no bill here (Limits shows it)
        assert_eq!(names, ["alt", "github", "aws", "do"]);
        assert_eq!(bills[1].spent, "-", "an unread bill is unknown, never $0");
        assert_eq!(bills[0].note, "$4,664 list work (23x)");
        assert_eq!(b.by_project[1].project, "unattributed");
    }

    #[test]
    fn the_bills_group_into_agents_ci_and_infra_each_with_our_cash_and_its_lanes() {
        let b = build(&file(&[]), NOW);
        let g: Vec<(&str, &str, &str)> = b
            .groups
            .iter()
            .map(|g| (g.name.text(), g.spent.text(), g.month.as_str()))
            .collect();
        // github is unread, so CI is aws
        assert_eq!(
            g,
            [
                ("Agents", "$200", "~$200"),
                ("CI", "$113", "~$380"),
                ("Infra", "$78", "~$224")
            ]
        );
        let bills = |i: usize| {
            b.groups[i]
                .bills
                .iter()
                .map(|x| x.account.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            (bills(0), bills(1), bills(2)),
            (vec!["alt"], vec!["github", "aws"], vec!["do"])
        );
        assert_eq!(
            b.by_lane,
            ["Agents: queue $175", "CI: ci $141", "Infra: infra $78"]
        );
        // with no CI bill read, the CI lane still shows, and an all-unread group is unknown
        let mut f = file(&[]);
        f.lines.retain(|l| l.name != "aws");
        let b = build(&f, NOW);
        assert_eq!(
            (b.groups[1].spent.text(), b.groups[1].month.as_str()),
            ("-", "-")
        );
        f.lines.retain(|l| l.name != "github");
        let b = build(&f, NOW);
        assert_eq!(b.groups.len(), 2);
        assert_eq!(
            b.by_lane,
            ["Agents: queue $175", "CI: ci $141", "Infra: infra $78"]
        );
    }

    #[test]
    fn needs_are_the_watchs_reasons_then_each_line_off_ok_they_do_not_name_then_the_age() {
        let b = build(
            &file(&["github unread since 2026-11-10T09:00: gh: no answer"]),
            NOW,
        );
        assert_eq!(
            b.needs,
            ["github unread since 2026-11-10T09:00: gh: no answer"]
        );
        assert!(b.flagged());
        // under a day unread: the watch is quiet, the tab says it now
        let b = build(&file(&[]), NOW);
        assert_eq!(b.needs, ["github unread: gh: no answer"]);
        // negative control: three hours old is stale, first
        let b = build(&file(&[]), NOW + 3 * 3600);
        assert!(b.stale);
        assert_eq!(
            b.needs[0],
            "stale: the fleet-budget runner last wrote it 3h ago"
        );
    }

    #[test]
    fn the_bills_table_filters_by_facet_state_and_word_and_sends_each_bill_once() {
        let names = |q: &str, s: &str| {
            let mut b = build(&file(&[]), NOW);
            let k = Keys {
                q,
                s,
                ..Keys::default()
            };
            b.view(k, 50);
            assert!(b.groups.iter().all(|g| g.bills.is_empty()), "sent once");
            b.rows.iter().map(|x| x.account.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names("", ""), ["alt", "github", "aws", "do"]);
        assert_eq!(names("group:ci", ""), ["github", "aws"]);
        assert_eq!(names("", "unread"), ["github"]);
        assert_eq!(names("aws", ""), ["aws"]);
        let mut b = build(&file(&[]), NOW);
        b.view(Keys::default(), 50);
        crate::assert_reads_back(&b);
        let t = b.table.unwrap();
        assert_eq!((t.total, t.shown), (4, 4));
        assert!(t.facets.iter().any(|f| f.key == "group"));
    }

    #[test]
    fn a_bill_someone_else_pays_is_no_bill_and_needs_no_look_here() {
        // the file never names it in `needs` (agent-usage budget skips paid_by); the line alone is dropped
        let b = build(&file(&[]), NOW);
        assert!(b
            .groups
            .iter()
            .flat_map(|g| &g.bills)
            .all(|x| x.account != "lazer"));
        assert!(b.needs.iter().all(|n| !n.text().contains("lazer")));
        // negative control: the same line with no payer is our bill, over its cap, and needs a look
        let mut f = file(&[]);
        f.lines.iter_mut().for_each(|l| l.paid_by = None);
        let b = build(&f, NOW);
        assert_eq!(b.needs[0], "lazer over its $50 cap ($228)");
        assert!(b.groups[0].bills.iter().any(|x| x.account == "lazer"));
    }

    #[test]
    fn all_well_flags_nothing_and_no_file_says_why() {
        let mut f = file(&[]);
        f.lines.retain(|l| l.status == "ok");
        assert!(!build(&f, NOW).flagged());
        let m = Budget {
            why: Some(Shown::note(&crate::reading::nothing_read("no such file"))),
            ..Budget::default()
        };
        assert!(m.flagged() && m.groups.is_empty());
    }

    #[test]
    fn another_schema_is_refused_not_misread() {
        let dir = std::env::temp_dir().join(format!("budget-schema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("budget.json");
        std::fs::write(&p, r#"{"schema":1,"total":{"spent":1}}"#).unwrap();
        assert!(load(&p).unwrap_err().contains("schema 1"));
        std::fs::write(&p, r#"{"schema":2,"total":{"spent":1}}"#).unwrap();
        assert!(load(&p).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
