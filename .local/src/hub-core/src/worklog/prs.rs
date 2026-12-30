//! The PRs no queue item claims, open or merged, each a row of the terminal's Work list beside the
//! finished tasks. They come from day-log's records: `merged[]` of every day and `open[]` of the
//! newest only, an older record's open PR being stale. Every item claims its PRs, a live one too,
//! so its open PR is not read as nobody's.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, TimeZone};
use serde_json::Value;

use super::Gathered;
use crate::boards;
use crate::display::Shown;
use crate::queue::{self, Item, State};
use crate::session_actions::Runner;
use crate::tasks::{self, Row};

/// One PR from a day-log record.
struct Pr {
    /// `owner/repo#N`, lowercased.
    key: String,
    repo: String,
    number: String,
    row: Row,
}

/// `owner/repo#N`, lowercased, from a PR's page.
fn url_key(url: &str) -> Option<String> {
    let parts: Vec<&str> = url.trim_end_matches('/').split('/').collect();
    let at = parts.iter().position(|p| *p == "pull" || *p == "pulls")?;
    let (owner, repo, n) = (
        parts.get(at.checked_sub(2)?)?,
        parts.get(at - 1)?,
        parts.get(at + 1)?,
    );
    Some(format!("{owner}/{repo}#{n}").to_lowercase())
}

/// A time as local `YYYY-MM-DDTHH:MM`.
fn local<Tz: TimeZone>(ts: &str, tz: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    DateTime::parse_from_rfc3339(ts.trim())
        .ok()
        .map(|t| t.with_timezone(tz).format("%Y-%m-%dT%H:%M").to_string())
}

/// An open PR's CI: that it is a draft, else its checks' state.
fn check_of(v: &Value) -> Option<String> {
    if v["draft"].as_bool() == Some(true) {
        return Some("draft".into());
    }
    v["ci"]
        .as_str()
        .map(|ci| format!("CI {}", ci.to_lowercase()))
}

fn pr_of<Tz: TimeZone>(v: &Value, open: bool, tz: &Tz) -> Option<Pr>
where
    Tz::Offset: std::fmt::Display,
{
    let url = v["url"].as_str()?;
    let key = url_key(url)?;
    let number = key.rsplit_once('#')?.1.to_string();
    let repo = v["repo"].as_str().unwrap_or("").to_string();
    let said = v["title"].as_str().unwrap_or("");
    let title = crate::text::clean(said);
    let kind = title.kind.clone();
    let shown = title.shown();
    let time = |k: &str| v[k].as_str().and_then(|t| local(t, tz));
    let row = Row {
        project: Some(boards::pr_project(v)),
        owner: Some("agent".into()),
        // The commit type its title led with, so `type:fix` finds tasks and PRs.
        r#type: kind,
        row_text: said.to_string(),
        title: Shown::name(if shown.is_empty() {
            said.trim()
        } else {
            &shown
        }),
        pr_ref: Some(format!("{repo}#{number}")),
        pr_url: Some(url.to_string()),
        ..if open {
            Row {
                state: "open".into(),
                stage: "review".into(),
                status: Some("open".into()),
                since: time("created_at"),
                ci: check_of(v),
                ..Row::default()
            }
        } else {
            Row {
                state: "done".into(),
                stage: "done".into(),
                status: Some("ok".into()),
                finished: time("merged_at"),
                ..Row::default()
            }
        }
    };
    Some(Pr {
        key,
        repo,
        number,
        row,
    })
}

/// The PR one word of an item's `pr` names. `owner/repo#N` and a URL say so outright. A legacy
/// `repo#N` looks the repo up among the PRs with that number. A bare number is the one PR with
/// that number in the item's project, or the only PR with that number anywhere.
fn claimed(word: &str, project: &str, by_number: &HashMap<&str, Vec<&Pr>>) -> Option<String> {
    let w = word.to_lowercase();
    if w.starts_with("http") {
        return url_key(&w);
    }
    let (repo, n) = w.split_once('#').unwrap_or(("", &w));
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if repo.contains('/') {
        return Some(w.clone());
    }
    let found = by_number.get(n)?;
    let only = |keep: &dyn Fn(&Pr) -> bool| {
        let mut hits = found.iter().filter(|p| keep(p));
        match (hits.next(), hits.next()) {
            (Some(one), None) => Some(one.key.clone()),
            _ => None,
        }
    };
    if !repo.is_empty() {
        let short = repo.trim_start_matches('.');
        return only(&|p| p.repo.trim_start_matches('.').eq_ignore_ascii_case(short));
    }
    let mine = |p: &Pr| {
        let named = p.row.project.as_deref();
        named.is_some_and(|n| n.eq_ignore_ascii_case(project))
    };
    only(&mine).or_else(|| only(&|_| true))
}

/// The rows of the PRs none of `items` claims, from day-log's records, oldest first.
fn unclaimed<Tz: TimeZone>(items: &[Item], days: &[(String, Value)], tz: &Tz) -> Vec<Row>
where
    Tz::Offset: std::fmt::Display,
{
    let list = |v: &Value, key: &str, open: bool| -> Vec<Pr> {
        let listed = v[key].as_array().into_iter().flatten();
        listed.filter_map(|p| pr_of(p, open, tz)).collect()
    };
    let merged = days.iter().flat_map(|(_, r)| list(r, "merged", false));
    let newest = days.last().into_iter();
    let open = newest.flat_map(|(_, r)| list(r, "open", true));
    // Merged first, so a PR also listed open reads as merged; the first record of a PR wins.
    let mut seen = HashSet::new();
    let prs: Vec<Pr> = merged
        .chain(open)
        .filter(|p| seen.insert(p.key.clone()))
        .collect();
    let mut by_number: HashMap<&str, Vec<&Pr>> = HashMap::new();
    for p in &prs {
        by_number.entry(p.number.as_str()).or_default().push(p);
    }
    let claims: HashSet<String> = items
        .iter()
        .flat_map(|i| i.pr_refs().map(move |w| (w, i.project.trim())))
        .filter_map(|(w, project)| claimed(w, project, &by_number))
        .collect();
    prs.into_iter()
        .filter(|p| !claims.contains(&p.key))
        .map(|p| p.row)
        .collect()
}

/// How far back each source goes: `queue items from <day>, merged PRs from <day>`.
fn reach(tasks: &[Row], days: &[(String, Value)]) -> Option<Shown> {
    let items = tasks.iter().filter_map(Row::done_at).min();
    let from = [
        items.map(|d| format!("queue items from {}", d.get(..10).unwrap_or(d))),
        days.first().map(|(d, _)| format!("merged PRs from {d}")),
    ];
    let from: Vec<String> = from.into_iter().flatten().collect();
    (!from.is_empty()).then(|| Shown::note_kept(&from.join(", ")))
}

fn gather<Tz: TimeZone>(items: &[Item], days: &[(String, Value)], tz: &Tz) -> Gathered
where
    Tz::Offset: std::fmt::Display,
{
    debug_assert!(days.is_sorted_by_key(|(d, _)| d));
    let mut rows = tasks::finished(items);
    let reach = reach(&rows, days);
    rows.extend(unclaimed(items, days, tz));
    Gathered {
        rows,
        errors: vec![],
        reach,
    }
}

/// The finished tasks and the PRs in the `daylog` records none claims. With no items every PR would look unclaimed, so a
/// failed queue read says that and shows no rows.
pub fn read(runner: &dyn Runner, daylog: &Path) -> Gathered {
    let items = match queue::list_since(runner, "all", super::FIRST_DAY) {
        Ok(items) => items,
        Err(e) => return super::unread(&e),
    };
    let mut errors = vec![];
    let mut days = vec![];
    for d in boards::days(daylog) {
        match boards::record(daylog, Some(&d)) {
            Some(r) => days.push((d, r)),
            None => errors.push(format!("day-log {d}: unreadable")),
        }
    }
    Gathered {
        errors: Shown::notes(errors),
        ..gather(&items, &days, &chrono::Local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worklog::{within, Window};
    use chrono::Utc;
    use serde_json::json;

    const AT: &str = "2026-11-08T09:30:00Z";

    fn item(state: State, project: &str, pr: &str) -> Item {
        Item {
            slug: "a".into(),
            state,
            project: project.into(),
            item_text: "a".into(),
            finished: (state == State::Done).then(|| AT.into()),
            pr: Some(pr.into()),
            ..Item::default()
        }
    }

    fn pr(repo: &str, n: u32) -> Value {
        json!({"repo": repo, "project": repo, "number": n, "title": format!("fix(x): pr {n}"),
            "url": format!("https://github.com/Kb/{repo}/pull/{n}"), "merged_at": AT,
            "created_at": AT})
    }

    fn merged(prs: &[Value]) -> Vec<(String, Value)> {
        vec![("2026-11-08".into(), json!({ "merged": prs }))]
    }

    fn lone(items: &[Item], days: &[(String, Value)]) -> Vec<String> {
        let rows = unclaimed(items, days, &Utc);
        rows.into_iter().filter_map(|r| r.pr_ref).collect()
    }

    #[test]
    fn an_item_claims_its_pr_and_a_pr_nobody_claims_gets_its_own_row() {
        let days = merged(&[pr(".dotfiles", 7), pr(".dotfiles", 8)]);
        let g = gather(&[item(State::Done, "p", "kb/.DOTFILES#7")], &days, &Utc);
        assert_eq!(g.rows.len(), 2);
        let r = &g.rows[1];
        assert_eq!(r.pr_ref.as_deref(), Some(".dotfiles#8"));
        assert_eq!((r.title.full(), r.r#type.as_deref()), ("pr 8", Some("fix")));
        assert_eq!(r.done_at(), Some("2026-11-08T09:30"));
        assert_eq!(
            g.reach.unwrap().full(),
            "queue items from 2026-11-08, merged PRs from 2026-11-08"
        );
        let live = item(State::Review, "p", "Kb/.dotfiles#7");
        assert_eq!(lone(&[live], &days), [".dotfiles#8"], "a live one claims");
    }

    #[test]
    fn a_short_pr_name_claims_only_the_one_pr_it_can_mean() {
        let both = merged(&[pr("other", 7), pr(".mine", 7)]);
        let claims = |project: &str, word: &str| lone(&[item(State::Done, project, word)], &both);
        assert_eq!(claims("other", "7"), [".mine#7"], "its own project's");
        assert_eq!(claims("nobody", "mine#7"), ["other#7"], "a legacy name");
        assert_eq!(claims("nobody", "7").len(), 2, "two it could mean");
        let one = merged(&[pr("only", 7)]);
        assert!(lone(&[item(State::Done, "nobody", "7")], &one).is_empty());
    }

    #[test]
    fn merged_wins_and_only_the_newest_record_says_what_is_open() {
        let mut draft = pr("r", 4);
        draft["draft"] = json!(true);
        let mut red = pr("r", 5);
        red["ci"] = json!("FAILURE");
        let days = [
            ("2026-11-07".to_string(), json!({"open": [pr("r", 1)]})),
            (
                "2026-11-08".to_string(),
                json!({"merged": [pr("r", 3)], "open": [pr("r", 3), draft, red]}),
            ),
        ];
        let rows = unclaimed(&[], &days, &Utc);
        let said: Vec<_> = rows
            .iter()
            .map(|r| (r.pr_ref.as_deref().unwrap(), r.ci.as_deref()))
            .collect();
        let want = [
            ("r#3", None),
            ("r#4", Some("draft")),
            ("r#5", Some("CI failure")),
        ];
        assert_eq!(said, want);
        // An open PR leads the merged ones, and stays in every window but a past day.
        let first = |w: Window| within(&rows, &w)[0].pr_ref.clone().unwrap();
        assert_eq!(first(Window::Since("2026-12-01".into())), "r#4");
        assert_eq!(first(Window::All), "r#4");
        assert_eq!(first(Window::Day("2026-11-08".into())), "r#3");
    }
}
