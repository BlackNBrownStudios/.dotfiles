//! What a pass marks or picks out around its gates, from the queue and the cluster words bash reads.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! gateway-why --harnesses F                       why the LiteLLM gateway cannot serve a run now, else nothing (pace.sh load_gateway_down)
//! outside-mark --projects LIST --cluster WORDS    records on each queued item what holds it from outside dispatch's own wait; prints what it could not write (pace.sh outside_mark)
//! sprint-tags < board                             keeps each queued board item's `sprint` tag in step with its row; prints each change (pace.sh sync_sprint_tags)
//! human-urgent --fresh-h H --now N --started LIST < items   the human's own work among them, one JSON line each (pace.sh human_urgent)

use super::ladder::harness_map;
use super::op::{text_out, Ops};
use super::pace::cluster_item;
use super::rowfacts::sprint_rows;
use super::runnow::{fresh_ask, slurp};
use super::sys;
use fleet_base::call::{need, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue::order::human_from;

/// Why the gateway cannot serve a run now: its unauthenticated /health/readiness must answer status
/// healthy with its database connected (budgets and keys live there). Unreadable refuses, as every
/// gate does.
pub(crate) fn gateway_why(
    harnesses: &str,
    fetch: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let map = harness_map(harnesses);
    let Some(url) = map.at("gateway").at("url").as_str() else {
        return Some(format!(
            "the gateway is unread ({harnesses} names no gateway.url)"
        ));
    };
    let ready = format!("{url}/health/readiness");
    let body = fetch(&ready)
        .and_then(|b| json::parse(b.trim()))
        .unwrap_or(Value::Null);
    let connected = Value::Str("connected".into());
    if body.at("status").as_str() == Some("healthy")
        && body.or("db", &connected).as_str() == Some("connected")
    {
        return None;
    }
    let said: Vec<&str> = ["status", "db"]
        .iter()
        .filter_map(|k| body.at(k).as_str())
        .collect();
    let said = if said.is_empty() {
        "no answer".to_owned()
    } else {
        said.join(", ")
    };
    Some(format!("the gateway is not ready ({ready}: {said})"))
}

pub(super) fn curl(url: &str) -> Option<String> {
    let r = sys::read(&["curl", "-sS", "-f", "-m", "10", url], None);
    r.ok().then_some(r.out)
}

fn queued_items() -> Vec<Value> {
    json::values(&sys::queue_read(&["list", "--json", "--state", "queued,held"]).out)
}

/// `agent-queue set <slug> <pairs>`, silent: whether it took.
pub(super) fn set(slug: &str, pairs: &[&str]) -> bool {
    let mut args = vec!["set", slug];
    args.extend_from_slice(pairs);
    sys::call_ran(sys::queue(&args)).code == 0
}

/// outside_mark: another open red ("cluster <fleet-shepherd infra>" for cluster work) is recorded as
/// the item's `outside_hold`, and cleared with an `outside_cleared` stamp once nothing holds it, so
/// `ready` and the queued age count only the wait dispatch itself owns (ask eUUTE6, ar-4554). The item
/// keeps no hold, so the pass weighs it as before. A board that cannot be read leaves a mark as it was.
/// What it could not write, a line each. `projects` and `words` are outside-mark's `--projects` and `--cluster`.
pub(super) fn outside_marks(projects: &str, words: &str) -> Vec<String> {
    let now = clock::utc_z(clock::now());
    let mut said = vec![];
    for it in queued_items() {
        if *it.at("hold") != Value::Null {
            continue;
        }
        let mut why = String::new();
        if !words.is_empty() && cluster_item(&it, projects) {
            why = format!("cluster {words}");
        }
        let was = it.str_at("outside_hold");
        if why == was {
            continue;
        }
        let slug = it.str_at("slug");
        if why.is_empty() {
            let cleared = format!("outside_cleared={now}");
            if !set(slug, &["outside_hold=", &cleared]) {
                said.push(format!(
                    "queue item {slug}: could not clear its outside hold ({was})"
                ));
            }
        } else if !set(slug, &[&format!("outside_hold={why}")]) {
            said.push(format!(
                "queue item {slug}: could not record its outside hold ({why})"
            ));
        }
    }
    said
}

fn outside_mark(c: &Call) -> Result<i32, String> {
    let said = outside_marks(need(c, "--projects")?, need(c, "--cluster")?);
    Ok(text_out(&said.join("\n")))
}

/// The item's tags with `sprint` added or taken out, or None when they already match its row.
fn retag(tags: &str, in_sprint: bool) -> Option<String> {
    let has = tags.split(' ').any(|t| t == "sprint");
    if has == in_sprint {
        return None;
    }
    Some(match in_sprint {
        true if tags.is_empty() => "sprint".to_owned(),
        true => format!("{tags} sprint"),
        false => tags
            .split_whitespace()
            .filter(|t| *t != "sprint")
            .collect::<Vec<_>>()
            .join(" "),
    })
}

/// sync_sprint_tags: an item promoted during an open sprint loses `sprint` when the sprint closes or
/// its row leaves it, and one queued before its row joined an open sprint gains it. A board that does
/// not read changes nothing, so an unreadable feed never strips sprint tags.
fn sprint_tags(c: &Call) -> Result<i32, String> {
    Ok(text_out(&sprint_changes(&c.stdin_text()?).join("\n")))
}

/// sprint-tags over `board` (the promote feed): each change it made or could not make, a line each.
pub(super) fn sprint_changes(board: &str) -> Vec<String> {
    if json::parse(board.trim()).is_none() {
        return vec![];
    }
    let open: Vec<(String, String)> = sprint_rows(board)
        .iter()
        .filter_map(|l| {
            let mut f = l.split('\t');
            (f.next() == Some("row")).then(|| {
                let p = f.next().unwrap_or_default().to_owned();
                (p, f.next().unwrap_or_default().to_owned())
            })
        })
        .collect();
    let mut said = vec![];
    for it in queued_items() {
        let (slug, row) = (it.str_at("slug"), it.str_at("row"));
        let Some((project, key)) = row.split_once(':') else {
            continue;
        };
        if slug.is_empty() || project.is_empty() || key.is_empty() {
            continue;
        }
        let in_sprint = open.iter().any(|(p, k)| p == project && k == key);
        let Some(tags) = retag(it.str_at("tags"), in_sprint) else {
            continue;
        };
        let why = if in_sprint {
            format!("added sprint tag ({row} is in an open sprint)")
        } else {
            format!("removed sprint tag ({row} left the open sprint)")
        };
        said.push(if set(slug, &[&format!("tags={tags}")]) {
            format!("queue item {slug}: {why}")
        } else {
            format!("queue item {slug}: agent-queue set failed, sprint tag left as it is (wanted: {why})")
        });
    }
    said
}

/// The human's own work among `items`, which their standing rule keeps clear of the weekly pace
/// (dotfiles AGENTS.md, "Hard limits on budgets"): the items they queued as urgent, their fresh asks,
/// and the first ready phase of each plan they approved, in queue order. A plan that is superseded, or
/// that the human floor already started a phase of this pass (`started`), gives none.
pub(super) fn human_urgent<'a>(
    items: &'a [Value],
    now: i64,
    fresh_h: f64,
    started: &str,
    superseded: impl Fn(&str) -> bool,
) -> Result<Vec<&'a Value>, String> {
    let mut plans: Vec<&str> = vec![];
    let mut out = vec![];
    for it in items {
        let (plan, mine) = (it.str_at("plan"), human_from(it));
        let mut first = false;
        if mine && !plan.is_empty() && !plans.contains(&plan) {
            plans.push(plan);
            first = !started.split('\n').any(|p| p == plan) && !superseded(plan);
        }
        let urgent = mine && it.at("priority").as_str() == Some("urgent");
        if urgent || fresh_ask(it, now, fresh_h)? || first {
            out.push(it);
        }
    }
    Ok(out)
}

fn human_urgent_op(c: &Call) -> Result<i32, String> {
    let fresh_h: f64 = need(c, "--fresh-h")?
        .parse()
        .map_err(|_| "human-urgent: --fresh-h is a number".to_string())?;
    let now = super::op::int(c, "--now")?;
    let items = slurp(&c.stdin_text()?)?;
    let out = human_urgent(
        &items,
        now,
        fresh_h,
        need(c, "--started")?,
        fleet_store::plans::superseded,
    )?;
    Ok(text_out(
        &out.iter()
            .map(|i| i.to_json())
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

pub(super) const OPS: &Ops = &[
    ("gateway-why", &["--harnesses"], 0, |c| {
        let why = gateway_why(need(c, "--harnesses")?, curl);
        Ok(text_out(&why.unwrap_or_default()))
    }),
    (
        "outside-mark",
        &["--projects", "--cluster"],
        0,
        outside_mark,
    ),
    ("sprint-tags", &[], 0, sprint_tags),
    (
        "human-urgent",
        &["--fresh-h", "--now", "--started"],
        0,
        human_urgent_op,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_gateway_is_ready_only_healthy_with_its_database() {
        let s = Scratch::new("gateway");
        let file = s.0.join("harnesses.json");
        write(&file, r#"{"gateway":{"url":"http://gw"}}"#);
        let file = file.display().to_string();
        let why = |body: Option<&str>| gateway_why(&file, |_| body.map(str::to_owned));
        assert_eq!(why(Some(r#"{"status":"healthy","db":"connected"}"#)), None);
        assert_eq!(why(Some(r#"{"status":"healthy"}"#)), None);
        assert_eq!(
            why(Some(r#"{"status":"healthy","db":"Not connected"}"#)).unwrap(),
            "the gateway is not ready (http://gw/health/readiness: healthy, Not connected)"
        );
        assert_eq!(
            why(None).unwrap(),
            "the gateway is not ready (http://gw/health/readiness: no answer)"
        );
        assert!(gateway_why("/no/file", |_| None)
            .unwrap()
            .contains("names no gateway.url"));
    }

    #[test]
    fn retag_adds_and_takes_sprint_only_when_the_row_moved() {
        assert_eq!(retag("", true).as_deref(), Some("sprint"));
        assert_eq!(retag("foo", true).as_deref(), Some("foo sprint"));
        assert_eq!(retag("a sprint b", false).as_deref(), Some("a b"));
        assert_eq!(retag("sprint", true), None);
        assert_eq!(retag("sprinter", false), None);
    }

    #[test]
    fn the_humans_work_is_urgent_asked_or_a_plans_first_phase() {
        let items = slurp(concat!(
            r#"{"slug":"u","priority":"urgent"}"#,
            r#"{"slug":"agent-u","priority":"urgent","from":"agent"}"#,
            r#"{"slug":"p1","plan":"/a.md"}"#,
            r#"{"slug":"p2","plan":"/a.md"}"#,
            r#"{"slug":"old","plan":"/old.md"}"#,
            r#"{"slug":"done","plan":"/done.md"}"#,
            r#"{"slug":"plain"}"#,
            r#"{"slug":"machine-plan","plan":"/m.md","from":"auto:plans"}"#,
        ))
        .unwrap();
        let got = human_urgent(&items, 0, 0.0, "/done.md", |p| p == "/old.md").unwrap();
        let slugs: Vec<&str> = got.iter().map(|i| i.str_at("slug")).collect();
        assert_eq!(slugs, ["u", "p1"]);
    }
}
