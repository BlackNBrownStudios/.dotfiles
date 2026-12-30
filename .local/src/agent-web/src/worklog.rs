//! Log's Work table: `GET /api/tasks/work`, the finished agent tasks on the one task list
//! (`hub_core::tasks::finished`, ar-8180). The whole finished history is one superset read kept in the
//! queue's event cache (`queue::Cache::ever`; its other list reaches back a week), narrowed here by the URL's day
//! window and the table's view, so a keystroke re-reads nothing. A live task is Flow's, so none is
//! a row here.

use axum::extract::{Query, State};
use axum::Json;
use chrono::NaiveDate;
use hub_core::queue::Item;
use hub_core::table::{self, View};
use hub_core::tasks::{self, Row};
use hub_core::worklog::Window;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::Shared;

/// The list the tab shows: what finished, by an agent. `stage:done` leaves out the live items, the
/// Flow tab's, and the human's own rows.
const DONE: &str = "stage:done owner:agent";

/// The view keys carry the table's `w` prefix (table.js), the same in the URL and here.
#[derive(Deserialize, Default)]
pub struct Q {
    #[serde(default)]
    wq: String,
    #[serde(default)]
    wsort: String,
    #[serde(default)]
    wdir: String,
    #[serde(default)]
    wpg: String,
    #[serde(default)]
    wday: String,
}

/// Failed work first, then the newest: the order a view draws until a header says otherwise.
fn attention(rows: &mut [Row]) {
    rows.sort_by(|a, b| {
        let failed = |r: &Row| r.status.as_deref() != Some("failed");
        failed(a)
            .cmp(&failed(b))
            .then_with(|| b.done_at().cmp(&a.done_at()))
    });
}

/// The page of rows the window and the view keep, Work's `layout::page_rows` a page.
fn shown(items: &[Item], errors: Vec<String>, q: &Q, today: NaiveDate) -> Value {
    let mut rows = tasks::finished(items);
    let window = Window::parse(&q.wday, today);
    rows.retain(|r| window.keeps_at(true, r.done_at()));
    attention(&mut rows);
    let view = View::new::<Row>(&format!("{DONE} {}", q.wq), "", &q.wsort, &q.wdir);
    let (mut kept, mut table) = view.summary(&rows);
    table.q = q.wq.clone();
    table.states.clear();
    table.legend = None;
    table.drawn_as(&tasks::WORK);
    table::page(
        &mut kept,
        &mut table,
        q.wpg.parse().unwrap_or(1),
        hub_core::layout::page_rows("work"),
    );
    let rows: Vec<Value> = kept
        .iter()
        .map(|t| {
            let mut v = json!(t);
            v["key"] = json!(t.key());
            v["at"] = json!(t.done_at());
            v
        })
        .collect();
    json!({
        "rows": rows,
        "errors": errors,
        "today": today.to_string(),
        "table": table,
    })
}

pub async fn get(State(s): State<Shared>, Query(q): Query<Q>) -> Json<Value> {
    let today = chrono::Local::now().date_naive();
    let mut errors = vec![];
    let items = s.queue.ever().await;
    let items = match items.as_ref() {
        Ok(i) => i.as_slice(),
        Err(e) => {
            errors.push(format!("agent-queue list: {e}"));
            &[]
        }
    };
    Json(shown(items, errors, &q, today))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::queue::State;

    fn done(slug: &str, at: &str, status: &str, project: &str) -> Item {
        Item {
            slug: slug.into(),
            state: State::Done,
            project: project.into(),
            item_text: format!("fix(x): {slug}"),
            finished: Some(at.into()),
            status: Some(status.into()),
            ..Item::default()
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
    }

    fn show(items: &[Item], q: &Q) -> Value {
        shown(items, vec![], q, today())
    }

    #[test]
    fn the_window_narrows_before_the_view_counts() {
        let items = [
            done("a", "2026-11-09T11:00:00Z", "ok", "a"),
            done("old", "2026-10-01T11:00:00Z", "ok", "a"),
            done("b", "2026-11-08T11:00:00Z", "failed", "b"),
        ];
        let v = show(&items, &Q::default());
        assert_eq!(v["table"]["total"], 2, "the default window is a week");
        let q = Q {
            wq: "project:b".into(),
            wday: "all".into(),
            ..Q::default()
        };
        let v = show(&items, &q);
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(v["rows"][0]["status"], "failed");
    }

    #[test]
    fn failed_work_leads_then_the_newest_and_a_live_item_is_no_row() {
        let mut live = done("live", "2026-11-09T12:00:00Z", "ok", "a");
        live.state = State::Running;
        let items = [
            done("old", "2026-11-07T11:00:00Z", "ok", "a"),
            done("new", "2026-11-09T11:00:00Z", "ok", "a"),
            done("bad", "2026-11-08T11:00:00Z", "failed", "a"),
            live,
        ];
        let v = show(&items, &Q::default());
        let keys: Vec<&str> = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["bad", "new", "old"]);
    }

    #[test]
    fn past_one_page_it_sends_the_asked_page_and_its_pager() {
        let per = hub_core::layout::page_rows("work");
        let items: Vec<Item> = (0..per + 5)
            .map(|n| done(&format!("s{n}"), "2026-11-09T11:00:00Z", "ok", "a"))
            .collect();
        let v = show(&items, &Q::default());
        assert_eq!(v["rows"].as_array().unwrap().len(), per);
        assert_eq!(v["table"]["pager"]["pages"], 2);
        assert_eq!(v["table"]["shown"], per + 5);
        let q = Q {
            wpg: "2".into(),
            ..Q::default()
        };
        let v = show(&items, &q);
        assert_eq!(v["rows"].as_array().unwrap().len(), 5);
        assert_eq!(v["table"]["pager"]["page"], 2);
        let one = [done("one", "2026-11-09T11:00:00Z", "ok", "a")];
        assert!(show(&one, &Q::default())["table"]["pager"].is_null());
    }
}
