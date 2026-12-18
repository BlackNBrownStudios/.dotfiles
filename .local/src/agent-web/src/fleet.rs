//! Sessions' Runners inner tab: hub-core's `fleet`, shared with the TUI. The files are read on
//! every request, so a file event shows at once; judge-eval's answer, the one slow part (seconds),
//! is kept (`Cache`) and handed in, waited on cold at most `COLD_WAIT`. A runner's page
//! (`/api/fleet/runner?name=`) is read only when it is opened, from the same judge-eval read. The accounts, tokens and Langfuse are the Costs tab's (costs.rs).
//! The answer judge's verdicts are a table of their own under the `v` key prefix (`vq`, `vs`,
//! `vsort`, `vdir`), on Log's Judges section and on the ask-judge runner page alike.

use hub_core::fleet::{self, who::Who, AskVerdict, Fleet, Paths, Verdict};
use hub_core::table::View;
use serde::Deserialize;
use serde_json::Value;

use std::time::Duration;
use tokio::sync::broadcast;

use crate::cache::{self, failed, off, within, EventCache, Keep};
use crate::infra::{paged, with_tables, ViewQuery};
use crate::Shared;

/// The files that reach the page as a `fleet` event (watcher.rs `classify`): the run ledger and
/// dispatch's verdicts. The chain record is an `outbox` event, which Runners re-reads on but
/// judge-eval does not read.
const KINDS: [&str; 1] = ["fleet"];
/// Not every ledger judge-eval scores pushes an event, and a verdict a minute late changes no
/// decision, so its answer is not kept past this.
const READ_FOR_SECS: u64 = 60;
/// judge-eval took 35 s at the median on razer, so the floor sits just under the TTL
/// (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const READ_EVERY: Duration = Duration::from_secs(45);

/// The one kept `judge-eval --all --json`, which Runners, Log's Judges and a judge's runner page
/// read. A failed run is not kept, so the next request runs it again. It is kept across a restart
/// too (`warm::kept`): cold, Runners waited the whole 35 s run and never drew within the deploy
/// check's 20 s (plan why-are-load-times-jiggly-breeze, P7d).
pub struct Cache(EventCache<Result<String, String>, READ_FOR_SECS>);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Cache(EventCache::new(events, &KINDS, "judge-eval").at_most_every(READ_EVERY))
    }

    /// Its judge-eval answer, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.0
    }

    pub async fn judge_eval(&self) -> Result<String, String> {
        self.0
            .get_if((), || fleet::judge_eval(&Paths::from_env()), Result::is_ok)
            .await
            .and_then(|r| r.as_ref().clone())
    }
}

/// The table view the page keeps in its URL. Runners shares `#sessions?...` with the Sessions
/// table, so its keys carry the `r` prefix (`rq`, `rs`, `rsort`, `rdir`; table.js `pre`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct FleetQuery {
    pub rq: String,
    pub rs: String,
    pub rsort: String,
    pub rdir: String,
    #[serde(flatten)]
    pub dispatch: DispatchQuery,
    #[serde(flatten)]
    pub verdicts: VerdictQuery,
}

/// The dispatch judge's verdicts' view, under the `d` prefix (`dq`, `ds`, `dsort`, `ddir`, `dpg`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct DispatchQuery {
    pub dq: String,
    pub ds: String,
    pub dsort: String,
    pub ddir: String,
    /// The page Log's list is on; a runner page lists the first.
    pub dpg: String,
}

impl DispatchQuery {
    fn view(&self) -> View {
        View::new::<Verdict>(&self.dq, &self.ds, &self.dsort, &self.ddir)
    }
}

/// The answer judge's verdicts' view, under the `v` prefix.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct VerdictQuery {
    pub vq: String,
    pub vs: String,
    pub vsort: String,
    pub vdir: String,
    /// The page Log's list is on; a runner page lists the first.
    pub vpg: String,
}

impl VerdictQuery {
    fn view(&self) -> View {
        View::new::<AskVerdict>(&self.vq, &self.vs, &self.vsort, &self.vdir)
    }
}

/// A runner's page: its name, required (a request without one is a 400), the answer judge's
/// verdicts' view, and the view keys of its lists (`RUNNER_TABLES`).
#[derive(Deserialize)]
pub struct RunnerQuery {
    pub name: String,
    #[serde(flatten)]
    pub verdicts: VerdictQuery,
    #[serde(flatten)]
    pub view: ViewQuery,
}

/// How long a runners read waits on a judge-eval with nothing kept (a start whose kept copy was
/// missing or past `kept::MAX_AGE`: 12 to 35 s on cachyos, 18.9 s on Runners' first open, ar-8373).
/// Past it the files draw with the judges still reading, and the read goes on to fill the cache.
const COLD_WAIT: Duration = Duration::from_secs(2); // mechanism: a page answers in about this

/// What the judges say while a cold judge-eval runs past `COLD_WAIT`.
const STILL_READING: &str =
    "still reading judge-eval (the server just started); the judges draw when it lands";

/// The last cold judge-eval that failed after its request gave up. The next request that gives
/// up shows it, never "still reading" forever, and no `ready` is sent for a failure, so a judge-eval
/// that fails slowly is not re-asked by the page in a loop (review of ar-8373).
static LATE_FAIL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// judge-eval's answer from the kept one, waited on cold at most `COLD_WAIT`; a cold read that
/// lands after that and succeeds sends `ready`, so the open page (list or runner) reads again.
async fn judge_eval(s: &Shared) -> Result<String, String> {
    let s = s.clone();
    let read = async move { s.fleet.judge_eval().await };
    let late = |r: &Result<String, String>| {
        let mut last = LATE_FAIL.lock().unwrap_or_else(|p| p.into_inner());
        match r {
            Ok(_) => {
                *last = None;
                cache::ready("judge-eval");
            }
            Err(e) => *last = Some(e.clone()),
        }
    };
    match within(COLD_WAIT, read, late).await {
        Some(r) => r.and_then(|r| r),
        None => Err(
            match LATE_FAIL.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                Some(e) => format!("judge-eval failed: {e}; reading it again"),
                None => STILL_READING.to_string(),
            },
        ),
    }
}

/// A runners read: the files afresh, judge-eval's answer from `judge_eval`.
pub async fn get(s: Shared, q: FleetQuery) -> String {
    let judge_eval = judge_eval(&s).await;
    let f = off(move || fleet::files_with(&Paths::from_env(), judge_eval))
        .await
        .unwrap_or_else(|e| Fleet {
            errors: vec![hub_core::display::Shown::note(&e)],
            ..Default::default()
        });
    render(f, &q)
}

/// The Fleet with its `who` rows cut to the view, the controls that drew them (`table`), and the
/// page of each verdict list Log lists, Judges' `layout::page_rows` a page, each with its own
/// summary (`judge.table`, `dispatch.table`).
fn render(mut f: Fleet, q: &FleetQuery) -> String {
    let per = hub_core::layout::page_rows("verdicts");
    f.judge
        .view(&q.verdicts.view(), q.verdicts.vpg.parse().unwrap_or(1), per);
    f.dispatch
        .view(&q.dispatch.view(), q.dispatch.dpg.parse().unwrap_or(1), per);
    let view = View::new::<Who>(&q.rq, &q.rs, &q.rsort, &q.rdir);
    let all = std::mem::take(&mut f.who);
    let (rows, table) = view.summary(&all);
    let out = serde_json::to_value(&f).map(|mut v| {
        v["who"] = serde_json::json!(rows);
        v["table"] = serde_json::json!(table);
        v
    });
    out.and_then(|v| serde_json::to_string(&v))
        .unwrap_or_else(|e| failed(&["workers", "who"], e.to_string()))
}

/// How many rows a page of each list on a runner's page holds: a glance at the runner's record,
/// not a long list. The runs, the activity, the calls, the per-rule eval and the answer judge's
/// cells and the intake steps are tables (`RUNNER_TABLES`) paged at this; the conf draws the rest
/// in place on its "+N more". The judges' verdicts list in Log, so that glance ends in a link
/// there instead; the answer judge's verdicts are its first page, cut here. Holds a runner
/// page under three screens at 1400x900 (tests/agent-web/phone/fixtures.mjs reads this line).
/// Live data, 2026-11-15, every list drawn: inbox-triage 4,955 px, shepherd 3,310; at 3 the
/// fixtures read ask-judge 2,380 (the tallest), at 4 it was 2,606, too close to 2,700. Revisit
/// when a list's row height or the page's sections change. Web only: the hub TUI scrolls the
/// whole page.
pub const RUNNER_ROWS: usize = 3;

/// A runner page's lists (`#sessions/runners/<name>`) and the prefix of each one's view keys in
/// the URL, beside the Sessions table's plain ones, Runners' `r` and the verdicts' `v`; fleet.js
/// `RUNNER_TABLES` is written from it.
pub const RUNNER_TABLES: [(&str, &str); 6] = [
    ("runs", "ur"),
    ("activity", "ua"),
    ("recent_calls", "uc"),
    ("rules", "ue"),
    ("cells", "uj"),
    ("steps", "us"),
];

/// One runner's page, read only when `#sessions/runners/<name>` opens, its lists under their own
/// views. An unknown name is the caller's 404. A judge's page takes judge-eval from `judge_eval`,
/// asked from the blocking read only when the page is a judge's.
pub async fn runner(s: Shared, q: RunnerQuery) -> Result<String, String> {
    let name = q.name.clone();
    let rt = tokio::runtime::Handle::current();
    let judge_eval = move || rt.block_on(judge_eval(&s));
    let mut r =
        off(move || fleet::runner::read_with(&Paths::from_env(), &name, &judge_eval)).await??;
    match &mut r.extras {
        fleet::runner::Extras::AskJudge { judge } => judge.view(&q.verdicts.view(), 1, RUNNER_ROWS),
        fleet::runner::Extras::DispatchVerdicts { dispatch } => {
            dispatch.view(&View::default(), 1, RUNNER_ROWS)
        }
        _ => {}
    }
    Ok(page(&r, &q.view))
}

/// The runner page's JSON: the reader's fields and `shown` (`RUNNER_ROWS`, the conf's cap), so the
/// page holds no copy of the cap.
#[derive(serde::Serialize)]
struct Page<'a> {
    #[serde(flatten)]
    runner: &'a fleet::runner::Runner,
    shown: usize,
}

/// The page, its lists sent once: as tables under their own view keys (`RUNNER_TABLES`), each a
/// page of `RUNNER_ROWS`, not also as the reader's fields.
fn page(r: &fleet::runner::Runner, q: &ViewQuery) -> String {
    let rules = r.registry.eval.as_ref().map_or(&[][..], |e| &e.rules[..]);
    let cells = match &r.extras {
        fleet::runner::Extras::AskJudge { judge } => &judge.cells[..],
        _ => &[],
    };
    let steps = match &r.extras {
        fleet::runner::Extras::Ingest { steps, .. } => &steps[..],
        _ => &[],
    };
    let [runs, activity, calls, rules_t, cells_t, steps_t] = RUNNER_TABLES;
    let p = Page {
        runner: r,
        shown: RUNNER_ROWS,
    };
    with_tables(
        &p,
        [
            (runs.0, paged(&r.runs, q, runs.1, RUNNER_ROWS)),
            (activity.0, paged(&r.activity, q, activity.1, RUNNER_ROWS)),
            (calls.0, paged(&r.calls.recent, q, calls.1, RUNNER_ROWS)),
            (rules_t.0, paged(rules, q, rules_t.1, RUNNER_ROWS)),
            (cells_t.0, paged(cells, q, cells_t.1, RUNNER_ROWS)),
            (steps_t.0, paged(steps, q, steps_t.1, RUNNER_ROWS)),
        ],
        |o| {
            // The lists inside a field of the page, which `with_tables` removes only at the top.
            for [field, part, list] in [
                ["calls", "", "recent"],
                ["registry", "eval", "rules"],
                ["extras", "judge", "cells"],
                ["extras", "", "steps"],
            ] {
                let mut v = o.get_mut(field);
                if !part.is_empty() {
                    v = v.and_then(|v| v.get_mut(part));
                }
                if let Some(m) = v.and_then(Value::as_object_mut) {
                    m.remove(list);
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;

    fn row(tier: u8, who: &str, state: &str) -> Who {
        Who {
            tier,
            kind: if tier == 1 { "lead" } else { "observe" }.into(),
            who: who.into(),
            state: state.into(),
            since: None,
            cost_24h: None,
            cost_estimated: false,
            purpose: Shown::default(),
            doing: Shown::default(),
            under: Shown::default(),
        }
    }

    fn fleet() -> Fleet {
        Fleet {
            who: vec![row(1, "shepherd", "working"), row(2, "briefing", "failed")],
            ..Fleet::default()
        }
    }

    fn who_of(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap()
    }

    fn read(q: &FleetQuery) -> serde_json::Value {
        who_of(&render(fleet(), q))
    }

    #[test]
    fn each_row_links_its_runner_page_on_sessions_runners() {
        let v = read(&FleetQuery::default());
        assert_eq!(v["who"].as_array().unwrap().len(), 2);
        assert_eq!(v["table"]["shown"], 2);
        assert_eq!(v["dispatch"]["table"]["total"], 0);
        assert_eq!(
            v["table"]["links"],
            serde_json::json!([{"who": "#sessions/runners/shepherd"}, {"who": "#sessions/runners/briefing"}])
        );
    }

    #[test]
    fn the_verdicts_view_rides_the_fleet_read_and_counts_every_verdict() {
        let uri = "/api/fleet?rq=lab&vs=wrong&vq=ship".parse().unwrap();
        let axum::extract::Query(q) =
            axum::extract::Query::<FleetQuery>::try_from_uri(&uri).unwrap();
        assert_eq!((q.rq.as_str(), q.verdicts.vs.as_str()), ("lab", "wrong"));
        let wrong = |question: &str| AskVerdict {
            question: Shown::note(question),
            score: "wrong".into(),
            ..Default::default()
        };
        let per = hub_core::layout::page_rows("verdicts");
        let mut f = fleet();
        f.judge.verdicts = (0..per + 5).map(|_| wrong("ship it?")).collect();
        f.judge.verdicts.push(wrong("which login?"));
        let v = who_of(&render(f.clone(), &q));
        assert_eq!(
            v["judge"]["verdicts"].as_array().unwrap().len(),
            per,
            "Log's first page"
        );
        assert_eq!(v["judge"]["table"]["shown"], per + 5);
        assert_eq!(v["judge"]["table"]["total"], per + 6);
        assert_eq!(v["judge"]["table"]["pager"]["pages"], 2);
        let uri = "/api/fleet?vs=wrong&vq=ship&vpg=2".parse().unwrap();
        let axum::extract::Query(two) =
            axum::extract::Query::<FleetQuery>::try_from_uri(&uri).unwrap();
        let v = who_of(&render(f, &two));
        assert_eq!(
            v["judge"]["verdicts"].as_array().unwrap().len(),
            5,
            "vpg=2 answers page 2"
        );
        assert_eq!(v["judge"]["table"]["pager"]["page"], 2);
    }

    #[test]
    fn the_dispatch_view_rides_the_fleet_read_and_counts_every_verdict() {
        let per = hub_core::layout::page_rows("verdicts");
        let mut f = fleet();
        f.dispatch.recent = (0..per + 3)
            .map(|i| fleet::Verdict {
                key: format!("row {i}"),
                ..Default::default()
            })
            .collect();
        let v = who_of(&render(f.clone(), &FleetQuery::default()));
        assert_eq!(v["dispatch"]["recent"].as_array().unwrap().len(), per);
        assert_eq!(v["dispatch"]["table"]["shown"], per + 3);
        assert_eq!(v["dispatch"]["table"]["pager"]["pages"], 2);
        let uri = "/api/fleet?dpg=2".parse().unwrap();
        let axum::extract::Query(two) =
            axum::extract::Query::<FleetQuery>::try_from_uri(&uri).unwrap();
        let v = who_of(&render(f, &two));
        assert_eq!(v["dispatch"]["recent"][0]["key"], format!("row {per}"));
        let uri = "/api/fleet?dq=project:game&ds=skip".parse().unwrap();
        let axum::extract::Query(game) =
            axum::extract::Query::<FleetQuery>::try_from_uri(&uri).unwrap();
        let mut f = fleet();
        f.dispatch.recent = [("dotfiles", "skip"), ("game", "skip"), ("game", "dispatch")]
            .map(|(project, verdict)| fleet::Verdict {
                project: project.into(),
                verdict: verdict.into(),
                ..Default::default()
            })
            .to_vec();
        let v = who_of(&render(f, &game));
        let rows = v["dispatch"]["recent"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            1,
            "a facet term and a chip keep only their rows"
        );
        assert_eq!(rows[0]["project"], "game");
        assert_eq!(
            v["dispatch"]["table"]["total"], 3,
            "the summary counts every verdict"
        );
    }

    #[test]
    fn a_runner_query_takes_its_name_the_verdicts_view_and_its_lists_keys() {
        let uri = "/api/fleet/runner?name=ask-judge&vs=passed&uaq=outcome:FAILED"
            .parse()
            .unwrap();
        let axum::extract::Query(r) =
            axum::extract::Query::<RunnerQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(
            (r.name.as_str(), r.verdicts.vs.as_str()),
            ("ask-judge", "passed")
        );
        assert_eq!(
            r.view.get("uaq").map(String::as_str),
            Some("outcome:FAILED"),
            "a list's keys reach its view beside the verdicts'"
        );
        let bare = "/api/fleet/runner?vs=passed"
            .parse::<axum::http::Uri>()
            .unwrap();
        assert!(
            axum::extract::Query::<RunnerQuery>::try_from_uri(&bare).is_err(),
            "no name is a bad request, not a lookup of the empty name"
        );
    }

    #[test]
    fn the_view_is_read_from_the_r_prefixed_keys() {
        let v = read(&FleetQuery {
            rs: "failed".into(),
            ..FleetQuery::default()
        });
        assert_eq!(v["who"].as_array().unwrap().len(), 1);
        assert_eq!(v["who"][0]["who"], "briefing");
        assert_eq!(v["table"]["links"][0]["who"], "#sessions/runners/briefing");
        let v = read(&FleetQuery {
            rq: "shep".into(),
            ..FleetQuery::default()
        });
        assert_eq!(v["who"][0]["who"], "shepherd");
    }

    #[test]
    fn a_runner_page_sends_each_list_as_a_table_under_its_own_keys() {
        let line = |i: usize| fleet::Outcome {
            verdict: if i.is_multiple_of(4) {
                "FAILED"
            } else {
                "WORKED"
            }
            .into(),
            ok: Some(!i.is_multiple_of(4)),
            at: Some(i as i64),
            text: Shown::default(),
        };
        let r = fleet::runner::Runner {
            runner: "inbox-triage".into(),
            activity: (0..20).map(line).collect(),
            calls: fleet::runner::PageCalls {
                recent: vec![Default::default(); 5],
                ..Default::default()
            },
            ..Default::default()
        };
        let q: ViewQuery = [("uaq".to_string(), "outcome:FAILED".to_string())].into();
        let v: Value = serde_json::from_str(&page(&r, &q)).unwrap();
        assert_eq!(v["name"], "inbox-triage");
        assert_eq!(v["shown"], RUNNER_ROWS);
        let a = &v["tables"]["activity"];
        let rows = a["rows"].as_array().unwrap();
        assert_eq!(rows.len(), RUNNER_ROWS, "a page of the five FAILED lines");
        assert!(rows.iter().all(|x| x["word"] == "FAILED"), "{rows:?}");
        assert_eq!(
            (a["table"]["shown"].as_u64(), a["table"]["total"].as_u64()),
            (Some(5), Some(20))
        );
        assert_eq!(
            v["tables"]["recent_calls"]["rows"]
                .as_array()
                .unwrap()
                .len(),
            RUNNER_ROWS,
            "another list's keys leave it whole"
        );
        for (name, _) in RUNNER_TABLES {
            assert!(v["tables"][name]["table"].is_object(), "{name}");
        }
        assert!(v.get("activity").is_none() && v.get("runs").is_none());
        assert!(
            v["calls"].get("recent").is_none(),
            "sent once, as its table"
        );
        assert!(v["calls"]["day"].is_object());
    }
}
