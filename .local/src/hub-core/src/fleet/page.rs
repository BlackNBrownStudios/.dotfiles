//! Sessions' Runners list and one runner's page, described once (`view`): every column, word,
//! figure and tone of both is written here; hub-tui's `pagedraw.rs` and agent-web's `page.js` only
//! draw them. The web wires the controls (`RUNNER_CTL`, `RELOAD_CTL`) and a run's log; the
//! terminal has keys for them.

use std::collections::HashMap;

use agent_core::fmt::{dash, dur_secs, pct, tokens, usd_opt};

use super::runner::{Extras, Runner, Totals, PAGE_ROWS, RUN_DAYS};
use super::who::Who;
use super::{
    AskVerdict, Call, Calls, Dispatch, Eval, Fleet, Judge, Outcome, Registry, Score, Verdict,
};
use crate::display::Shown;
use crate::jobs::{self, Job, State};
use crate::links::{Kind, Link};
use crate::outbox::Step;
use crate::table::{self, Keys, PhoneTable, Row as _, Summary, View};
use crate::view::{clock, Cell, Col, Ctl, Fold, Head, Part, Row, Run, Section, Table, Tile, Tone};

/// The Runners list: its view keys' prefix, its element id and its search box's hint.
pub const RUNNERS_PRE: &str = "r";
pub const RUNNERS_ID: &str = "runners";
pub const RUNNERS_HINT: &str = "search, or kind:lead state:failed -who:shepherd";

/// The web's controls: a runner's run, stop and restart with the conf reload (`target` the
/// runner), and the reload alone (`target` the runner, or empty on the list).
pub const RUNNER_CTL: &str = "runner-verbs";
pub const RELOAD_CTL: &str = "runners-reload";

/// The answer judge's verdicts, filtered on the server so its chips count every verdict: their
/// view keys' prefix (`fleet::Judge::view`) and their table's id.
pub const VERDICTS_PRE: &str = "v";
const VERDICTS_ID: &str = "runner-v";

/// `[ ]` and Esc on a runner's page.
pub const PAGE_KEYS: &str = "[ ] runner  Esc all runners";
/// Where the terminal reads a run's log; the web opens it under the list.
const RUN_LOG_KEYS: &str = "a run's log: Infra's Jobs, h on the runner's row";

/// Writes `RUNNER_TABLES` and each list's element id (`runner-<prefix>`) from one roster.
macro_rules! lists {
    ($(($name:literal, $pre:literal)),* $(,)?) => {
        /// A runner page's lists and the prefix of each one's view keys in the Sessions URL:
        /// agent-web reads its keys under these and fleet.js `RUNNER_TABLES` is written from them
        /// (assets.rs `generated`).
        pub const RUNNER_TABLES: [(&str, &str); 6] = [$(($name, $pre)),*];
        /// Each list's element id, in `RUNNER_TABLES` order.
        const IDS: [&str; 6] = [$(concat!("runner-", $pre)),*];
    };
}

lists![
    ("runs", "ur"),
    ("activity", "ua"),
    ("recent_calls", "uc"),
    ("rules", "ue"),
    ("cells", "uj"),
    ("steps", "us"),
];

/// The view each list is drawn under, in `RUNNER_TABLES` order, and the page of `per` rows each
/// one keeps: none for the terminal, which draws every list the reader kept.
#[derive(Debug, Default, Clone)]
pub struct RunnerOpts {
    pub views: [View; 6],
    pub pages: Option<[usize; 6]>,
    pub per: usize,
}

impl RunnerOpts {
    /// Each list's view and page from a request's query, under its `RUNNER_TABLES` keys, `per`
    /// rows a page.
    pub fn of(q: &HashMap<String, String>, per: usize) -> Self {
        let k = |i: usize| Keys::of(q, RUNNER_TABLES[i].1);
        Self {
            views: [
                k(0).view::<Job>(),
                k(1).view::<Outcome>(),
                k(2).view::<Call>(),
                k(3).view::<Score>(),
                k(4).view::<super::Cell>(),
                k(5).view::<Step>(),
            ],
            pages: Some(std::array::from_fn(|i| k(i).page())),
            per,
        }
    }
}

/// List `name`'s rows under its view, cut to the page its keys ask for when the surface pages.
fn view<'r, R: table::Row>(rows: &'r [R], name: &str, o: &RunnerOpts) -> (Vec<&'r R>, Summary) {
    let i = table::place(&RUNNER_TABLES, name);
    let (mut shown, mut t) = o.views[i].summary(rows);
    if let Some(pages) = &o.pages {
        table::page(&mut shown, &mut t, pages[i], o.per);
    }
    (shown, t)
}

/// A runner page's runs as a phone card draws them (the page shows four of `Job`'s columns):
/// when it started leads, its result is the state.
pub const RUNS: PhoneTable = PhoneTable {
    columns: &["started", "took", "result", "detail"],
    lead: "started",
    glance: &["result", "took", "detail"],
    status: "result",
};

/// An intake runner's steps as a phone card draws them: `Step`'s columns less `id` and `lane`,
/// which the page shows inside action and line.
pub const STEPS: PhoneTable = PhoneTable {
    columns: &["when", "action", "project", "line", "why", "by"],
    lead: "line",
    glance: &["action", "when"],
    status: "action",
};

/// List `name` as its table part under its keys and id, or `none` when it holds no row at all
/// (no bar over nothing).
fn list(name: &str, t: Table, none: Option<Part>) -> Option<Part> {
    if t.view.as_ref().is_some_and(|v| v.total == 0) {
        return none;
    }
    let i = table::place(&RUNNER_TABLES, name);
    Some(Part::table(Table {
        pre: RUNNER_TABLES[i].1,
        id: IDS[i],
        hint: "search",
        ..t
    }))
}

/// A cell of a cut text: its short words, the whole on hover when they differ.
fn said(s: &Shown, tone: Tone) -> Cell {
    Cell {
        tip: (s.text() != s.full()).then(|| Shown::note_kept(s.full())),
        ..Cell::tone(s.text(), tone)
    }
}

/// A duration in milliseconds as seconds, or `-`.
fn secs(ms: Option<u64>) -> String {
    ms.map_or("-".into(), |ms| dur_secs(ms as f64 / 1000.0))
}

/// judge-eval's percent as it gives it, or `-` with none.
fn share(x: Option<f64>) -> String {
    x.map_or("-".to_string(), |x| format!("{x}%"))
}

/// `+N older` under a list that holds more than it shows.
fn older(n: usize) -> Option<Shown> {
    (n > 0).then(|| Shown::note_kept(&format!("+{n} older")))
}

/// A tile's label from `vocab::TILES`.
fn tile(key: &str, value: &str, hue: &'static str, sub: Vec<Run>) -> Tile {
    Tile {
        label: Shown::name(crate::vocab::tile(key)),
        value: Shown::note_kept(value),
        hue,
        sub,
        ..Tile::default()
    }
}

fn sub(text: &str) -> Vec<Run> {
    (!text.is_empty())
        .then(|| Run::new(text, Tone::Dim))
        .into_iter()
        .collect()
}

/// A head with its name, count, tone and line.
fn counted_head(name: &str, count: Option<String>, tone: Tone, says: Option<&str>) -> Option<Head> {
    Some(Head {
        count,
        ..Head::new(name, tone, says)
    })
}

/// What each kind means: reference text, which the web keeps shut under a fold and the terminal
/// draws open; none when the legend is empty.
fn legend_fold(legend: &[Shown]) -> Option<Part> {
    let lines = Part::lines(legend.iter().map(Shown::full), Tone::Plain);
    (!lines.is_empty()).then(|| Part::Fold {
        fold: Fold::web("kinds"),
        name: Shown::note_kept("What each kind means"),
        parts: lines,
    })
}

/// The Runners list under `view`: the reload, the read's errors, the lanes' legend, the leads
/// nobody runs, then every runner with no timer of its own and the leads (`who::Who`); `now`
/// tells each age.
pub fn runners_page(f: &Fleet, view: &View, now: i64) -> Vec<Section> {
    let (shown, t) = view.summary(&f.who);
    let mut parts = vec![Part::Ctl(Ctl::new(RELOAD_CTL, ""))];
    parts.extend(f.errors.iter().map(|e| Part::Tiles {
        tiles: vec![Tile::figure("Read", "Error", Tone::Warn).noted(e.full())],
    }));
    parts.extend(legend_fold(&f.legend));
    if !f.unled.is_empty() {
        parts.push(Part::Line {
            runs: vec![Run {
                tone: Tone::Warn,
                ..Run::link(
                    f.unled.full(),
                    Link::to(Kind::Section, "sessions/sessions").href(),
                )
            }],
        });
    }
    let costs = Link::tab("costs").href();
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, w)| who_row(w, t.links.get(i).and_then(|l| l.get("who")), &costs, now))
        .collect();
    parts.push(Part::table(Table {
        pre: RUNNERS_PRE,
        id: RUNNERS_ID,
        hint: RUNNERS_HINT,
        head: counted_head(
            "Runners",
            Some(t.count()),
            Tone::Plain,
            Some(&crate::costs::spend_badge()),
        ),
        cols: vec![
            Col::new("kind", "kind", false, 5),
            Col::new("who", "who", false, 0).capped(18).lead(),
            Col::new("state", "state", false, 0).pill(),
            Col::new("cost", "cost 24h", true, 2),
            Col::new("since", "since", true, 4),
            Col::new("for", "for", false, 3).capped(40),
            Col::new("doing", "doing now", false, 1).flex(12),
            Col::new("under", "under it", false, 6).capped(22),
        ],
        rows,
        empty: Some(Shown::note_kept(
            "No runner without a timer in ~/.config/agentctl/agents; scheduled ones are on Schedules.",
        )),
        view: Some(t),
        ..Table::default()
    }));
    vec![Section {
        id: RUNNERS_ID,
        head: None,
        parts,
    }]
}

/// A runner's row: its name opens its page, its state is the pill `Who::tone` colours, its cost
/// opens Costs (`~` when part of it is estimated from tokens).
fn who_row(w: &Who, page: Option<&String>, costs: &str, now: i64) -> Row {
    let state = w.tone(&w.state).map_or(Tone::Plain, Tone::level);
    let cost = w.cost_24h.map_or_else(
        || Cell::new("-"),
        |c| Cell {
            href: Some(costs.to_string()),
            ..Cell::new(&format!(
                "{}{}",
                if w.cost_estimated { "~" } else { "" },
                usd_opt(Some(c))
            ))
        },
    );
    Row {
        key: Some(w.who.clone()),
        ..Row::of(vec![
            Cell::tone(&w.kind, Tone::Dim),
            Cell {
                href: page.cloned(),
                ..Cell::new(&w.who)
            },
            Cell::tone(&w.state, state),
            cost,
            Cell::new(&w.since.map_or("-".into(), |s| dur_secs((now - s) as f64))),
            said(&w.purpose, Tone::Plain),
            said(&w.doing, Tone::Plain),
            said(&w.under, Tone::Dim),
        ])
    }
}

/// One runner's page (`#sessions/runners/<runner>`, Enter on a Runners row): what it is now, its
/// 14 days of runs, its status and activity, its calls, what the registry says, its lane's extras
/// (`DETAIL=` in its conf), its conf and, last and folded, its instructions, which run to hundreds
/// of lines. `o` holds each list's view and page; `now` tells each clock.
pub fn runner_page(r: &Runner, o: &RunnerOpts, now: i64) -> Vec<Section> {
    let mut out = vec![summary(r, now), runs(r, o, now), status(r, o, now)];
    out.push(calls(r, o, now));
    out.push(registry(&r.registry, o, now));
    out.extend(extras(&r.extras, o, now));
    out.push(conf(r));
    out
}

/// Its name and lane, the read's errors, what it is for, its controls, then its state, next run,
/// 14 days of runs and 24h of calls as tiles, and its status file's own line.
fn summary(r: &Runner, now: i64) -> Section {
    let mut parts: Vec<Part> = r
        .errors
        .iter()
        .map(|e| Part::Tiles {
            tiles: vec![Tile::figure("Read", "Error", Tone::Warn).noted(e.full())],
        })
        .collect();
    parts.push(Part::Keys { keys: PAGE_KEYS });
    if !r.description.is_empty() {
        parts.push(Part::Line {
            runs: vec![Run {
                text: r.description.clone(),
                tone: Tone::Plain,
                href: None,
            }],
        });
    }
    // A KIND=call conf runs only when its caller calls it, and agentctl refuses a conf with no KIND, so
    // neither has a pass to start or stop.
    let verbs = matches!(r.registry.kind.as_str(), "oneshot" | "persistent");
    parts.push(Part::Ctl(Ctl::new(
        if verbs { RUNNER_CTL } else { RELOAD_CTL },
        &r.runner,
    )));
    parts.push(summary_tiles(r, now));
    if let Some(d) = r.status.get("detail").filter(|d| !d.is_empty()) {
        parts.push(Part::line(&format!("Status: {d}"), Tone::Plain));
    }
    Section {
        id: "runner",
        head: counted_head(
            &r.runner,
            None,
            Tone::Plain,
            Some(if r.lane.is_empty() {
                "no lane"
            } else {
                &r.lane
            }),
        ),
        parts,
    }
}

/// Its state, next run, 14 days of runs and 24h of calls as tiles.
fn summary_tiles(r: &Runner, now: i64) -> Part {
    let state = match r.state.as_str() {
        "running" => (
            "b-working",
            r.running_since
                .map_or(String::new(), |t| format!("since {}", clock(t, now))),
        ),
        "off" => ("b-parked", String::new()),
        _ => ("c1", String::new()),
    };
    let day = &r.calls.day;
    let failed = Run::new(
        &format!("{} failed", r.failed_total),
        if r.failed_total > 0 {
            Tone::Bad
        } else {
            Tone::Dim
        },
    );
    let errors = match day.cost {
        None => format!("{} errors", day.errors),
        Some(c) => format!("{} errors, {}", day.errors, usd_opt(Some(c))),
    };
    Part::Tiles {
        tiles: vec![
            tile("state", &r.state, state.0, sub(&state.1)),
            tile(
                "next",
                &r.next.map_or("-".into(), |t| clock(t, now)),
                "c1",
                sub(if r.next.is_some() {
                    ""
                } else {
                    "no timer, no retry"
                }),
            ),
            tile("runs_14d", &r.runs_total.to_string(), "c1", vec![failed]),
            tile(
                "calls_24h",
                &day.calls.to_string(),
                if day.errors > 0 { "b-needs" } else { "c1" },
                sub(&errors),
            ),
        ],
    }
}

/// Its runs of the last 14 days (runs.jsonl): a line of runs and failures by day, then the runs,
/// each row keyed by its job (`jobs::page::key`) so the web opens its log.
fn runs(r: &Runner, o: &RunnerOpts, now: i64) -> Section {
    let mut parts = vec![Part::Keys { keys: RUN_LOG_KEYS }];
    parts.extend(day_line(r));
    let (shown, mut t) = view(&r.runs, "runs", o);
    t.drawn_as(&RUNS);
    let rows = shown
        .iter()
        .map(|j| Row {
            key: Some(jobs::page::key(j)),
            ..Row::of(vec![
                Cell::new(&j.started.map_or("-".into(), |t| clock(t, now))),
                Cell::new(&j.secs.map_or("-".into(), |x| dur_secs(x as f64))),
                run_result(j),
                said(&j.detail, Tone::Dim),
            ])
        })
        .collect();
    let call = if r.registry.kind == "call" {
        format!(" ({}; its calls are below)", r.registry.trigger.full())
    } else {
        String::new()
    };
    let none = Part::line(&format!("no run in {RUN_DAYS} days{call}"), Tone::Plain);
    parts.extend(list(
        "runs",
        Table {
            cols: vec![
                Col::new("started", "started", true, 0),
                Col::new("took", "took", true, 2),
                Col::new("result", "result", false, 1).pill(),
                Col::new("detail", "detail", false, 3).flex(12),
            ],
            rows,
            empty: Some(Shown::note_kept(&format!("No run in {RUN_DAYS} days."))),
            more: older(r.runs_older as usize),
            view: Some(t),
            ..Table::default()
        },
        Some(none),
    ));
    Section {
        id: "runs",
        head: counted_head(
            "Runs",
            Some(r.runs_total.to_string()),
            Tone::warn_if(r.failed_total > 0, Tone::Plain),
            Some(&format!("{RUN_DAYS} days of runs.jsonl")),
        ),
        parts,
    }
}

/// Runs and failures by day, for each day with a run: the figures are body text (a day with a
/// failure red), only the label is dim, so the line wraps as data on a phone.
fn day_line(r: &Runner) -> Option<Part> {
    let days: Vec<Run> = r
        .days
        .iter()
        .filter(|x| x.runs > 0)
        .map(|x| {
            Run::new(
                &format!("{} {}/{}", x.day, x.runs, x.failed),
                if x.failed > 0 { Tone::Bad } else { Tone::Plain },
            )
        })
        .collect();
    (!days.is_empty()).then(|| {
        let mut runs = vec![Run::new("runs/failed by day:", Tone::Dim)];
        runs.extend(days);
        Part::Line { runs }
    })
}

/// A run's result as its pill: a run still going or waiting says so, a passed one is green and a
/// failed one red.
fn run_result(j: &Job) -> Cell {
    let word = |w: &str| {
        if j.result.is_empty() {
            w.to_string()
        } else {
            j.result.clone()
        }
    };
    match j.state {
        State::Running => Cell::tone(&word("running"), Tone::Dim),
        State::Queued => Cell::tone(&word("waiting"), Tone::Warn),
        State::Done => Cell::tone(&word("done"), j.ok.map_or(Tone::Plain, ok_tone_of)),
    }
}

fn ok_tone_of(ok: bool) -> Tone {
    if ok {
        Tone::Ok
    } else {
        Tone::Bad
    }
}

/// The runs a runner page's Runs table shows, in its rows' order: the web opens the log of the
/// row clicked by its place.
pub fn runs_shown<'r>(r: &'r Runner, o: &RunnerOpts) -> Vec<&'r Job> {
    view(&r.runs, "runs", o).0
}

/// An outcome's ok as its pill's tone: a failure red, no verdict amber.
fn ok_tone(ok: Option<bool>) -> Tone {
    match ok {
        Some(false) => Tone::Bad,
        None => Tone::Warn,
        Some(true) => Tone::Ok,
    }
}

/// Its status file's keys, `updated` and `next` as clocks.
fn status_keys(r: &Runner, now: i64) -> Part {
    if r.status.is_empty() {
        return Part::line("No status file.", Tone::Plain);
    }
    let rows = r
        .status
        .iter()
        .map(|(k, v)| {
            let v = match (k.as_str(), v.parse::<i64>()) {
                ("updated" | "next", Ok(t)) => clock(t, now),
                _ => v.clone(),
            };
            Row::of(vec![Cell::new(k), Cell::new(&v)])
        })
        .collect();
    Part::table(Table {
        cols: vec![
            Col::new("key", "key", false, 0).lead(),
            Col::new("value", "value", false, 0).flex(20),
        ],
        rows,
        ..Table::default()
    })
}

/// Its status file's keys, then its activity log, newest first.
fn status(r: &Runner, o: &RunnerOpts, now: i64) -> Section {
    let mut parts = vec![status_keys(r, now)];
    let (shown, t) = view(&r.activity, "activity", o);
    let rows = shown
        .iter()
        .map(|a| {
            Row::of(vec![
                Cell::new(&a.at.map_or("-".into(), |t| clock(t, now))),
                Cell::tone(&a.verdict, ok_tone(a.ok)),
                said(&a.text, Tone::Dim),
            ])
        })
        .collect();
    parts.extend(list(
        "activity",
        Table {
            cols: vec![
                Col::new("when", "when", true, 0),
                Col::new("outcome", "outcome", false, 0).pill(),
                Col::new("text", "text", false, 1).flex(12),
            ],
            rows,
            empty: Some(Shown::note_kept("No activity line.")),
            view: Some(t),
            ..Table::default()
        },
        None,
    ));
    Section {
        id: "status",
        head: counted_head(
            "Status and activity",
            None,
            Tone::Plain,
            Some("its status file, then activity.log"),
        ),
        parts,
    }
}

/// One totals row of calls.jsonl: a floor (`+`) on the week when it starts past the tail read.
fn totals(label: &str, t: &Totals, plus: &str) -> Row {
    Row::of(vec![
        Cell::new(label),
        Cell::new(&format!("{}{plus}", t.calls)),
        Cell::tone(
            &format!("{}{plus}", t.errors),
            if t.errors > 0 { Tone::Bad } else { Tone::Plain },
        ),
        Cell::new(&format!("{}{plus}", tokens(Some(t.tokens as f64)))),
        Cell::new(&match t.cost {
            None => "-".to_string(),
            c => format!("{}{plus}", usd_opt(c)),
        }),
        Cell::new(&secs(t.p50_ms)),
    ])
}

/// Its calls over 24h and 7d (calls.jsonl), then the newest, each with its Langfuse trace.
fn calls(r: &Runner, o: &RunnerOpts, now: i64) -> Section {
    let c = &r.calls;
    let plus = if c.partial { "+" } else { "" };
    let mut parts = vec![];
    if c.partial {
        parts.push(Part::Tiles {
            tiles: vec![Tile::figure("7d coverage", "Partial", Tone::Warn)
                .noted("7d is a floor: the week starts past the tail read")],
        });
    }
    parts.push(Part::table(Table {
        cols: vec![
            Col::new("span", "", false, 0).lead(),
            Col::new("calls", "calls", true, 0),
            Col::new("errors", "errors", true, 0),
            Col::new("tokens", "tokens", true, 1),
            Col::new("cost", "$", true, 2),
            Col::new("p50", "p50", true, 3),
        ],
        rows: vec![totals("24h", &c.day, ""), totals("7d", &c.week, plus)],
        ..Table::default()
    }));
    let (shown, t) = view(&c.recent, "recent_calls", o);
    let rows = shown.iter().map(|x| call_row(x, now)).collect();
    parts.extend(list(
        "recent_calls",
        Table {
            cols: vec![
                Col::new("when", "when", true, 0),
                Col::new("took", "took", true, 2),
                Col::new("model", "model", false, 4),
                Col::new("cost", "$", true, 3),
                Col::new("tokens", "tokens", true, 5),
                Col::new("ok", "ok", false, 0).pill(),
                Col::new("trace", "trace", false, 1),
            ],
            rows,
            empty: Some(Shown::note_kept("No call in the tail read.")),
            view: Some(t),
            ..Table::default()
        },
        None,
    ));
    Section {
        id: "calls",
        head: counted_head(
            "Calls",
            None,
            Tone::warn_if(c.day.errors > 0, Tone::Plain),
            Some("calls.jsonl"),
        ),
        parts,
    }
}

/// A call: when, how long, its model, cost and tokens, ok or error, and its Langfuse trace (its
/// id when it has none).
fn call_row(x: &Call, now: i64) -> Row {
    let trace = if x.link.is_empty() {
        Cell::tone(&x.id, Tone::Dim)
    } else {
        Cell {
            href: Some(x.link.clone()),
            ..Cell::new("Langfuse")
        }
    };
    Row::of(vec![
        Cell::new(&clock(x.at, now)),
        Cell::new(&secs(Some(x.ms))),
        Cell::tone(&x.model, Tone::Dim),
        Cell::new(&usd_opt(x.cost)),
        Cell::new(&tokens(Some(x.tokens as f64))),
        if x.ok {
            Cell::tone("ok", Tone::Ok)
        } else {
            Cell::tone("error", Tone::Bad)
        },
        trace,
    ])
}

/// What the registry says: its role and what the role takes away, model, prompt and its sha,
/// effect, trigger and 24h of calls, the newest call's trace, and a judge's per-rule eval.
fn registry(g: &Registry, o: &RunnerOpts, now: i64) -> Section {
    let c = &g.calls;
    let prompt = prompt_of(g);
    let mut parts = vec![Part::Line {
        runs: vec![
            Run::new(
                if g.role.is_empty() {
                    "no role"
                } else {
                    &g.role
                },
                Tone::Head,
            ),
            Run {
                text: g.caps.clone(),
                tone: Tone::Dim,
                href: None,
            },
        ],
    }];
    if !g.role_desc.is_empty() && g.role_desc.full() != g.caps.full() {
        parts.push(Part::line(
            &format!("Role: {}", g.role_desc.full()),
            Tone::Plain,
        ));
    }
    parts.push(Part::Tiles {
        tiles: vec![
            Tile::figure("Model", dash(&g.model), Tone::Plain),
            Tile::figure("Prompt", &prompt, Tone::Plain),
            Tile::figure("Effect", dash(&g.effect_mode), Tone::Plain),
        ],
    });
    parts.push(calls_line(g.trigger.full(), c));
    parts.extend(c.recent.first().map(|x| last_call(x, now)));
    if let Some(e) = &g.eval {
        parts.push(Part::Fold {
            fold: Fold::web("rules"),
            name: Shown::note_kept("Per rule, under its current prompt"),
            parts: rules(e, o).into_iter().collect(),
        });
    }
    Section {
        id: "registry",
        head: counted_head("Registry", None, Tone::Plain, None),
        parts,
    }
}

/// The prompt's file name and its sha (the calls', else judge-eval's), or `-` with none.
fn prompt_of(g: &Registry) -> String {
    if g.prompt_path.is_empty() {
        return "-".to_string();
    }
    let sha = if g.calls.prompt_sha.is_empty() {
        g.eval.as_ref().map_or("", |e| e.prompt_sha.as_str())
    } else {
        &g.calls.prompt_sha
    };
    let base = g.prompt_path.rsplit('/').next().unwrap_or("");
    format!("{base} {sha}")
}

/// Its trigger and 24h of calls: count, errors (red when any), cost, tokens and p95.
fn calls_line(trigger: &str, c: &Calls) -> Part {
    Part::Line {
        runs: vec![
            Run::new(
                &format!("trigger {} | 24h: {} calls,", dash(trigger), c.n_24h),
                Tone::Plain,
            ),
            Run::new(
                &format!("{} errors,", c.errors_24h),
                if c.errors_24h > 0 {
                    Tone::Bad
                } else {
                    Tone::Plain
                },
            ),
            Run::new(
                &format!(
                    "{}, {} tokens, p95 {}",
                    usd_opt(c.cost_24h),
                    tokens(Some(c.tokens_24h as f64)),
                    secs(c.p95_ms)
                ),
                Tone::Plain,
            ),
        ],
    }
}

/// The newest call: when, how long, ok or error (red), and its trace.
fn last_call(x: &Call, now: i64) -> Part {
    let tone = if x.ok { Tone::Dim } else { Tone::Bad };
    let said = format!(
        "last call {} {} {}",
        clock(x.at, now),
        secs(Some(x.ms)),
        if x.ok { "ok" } else { "error" }
    );
    let trace = if x.link.is_empty() {
        Run::new(&x.id, Tone::Dim)
    } else {
        Run::link(&x.link, x.link.clone())
    };
    Part::Line {
        runs: vec![Run::new(&said, tone), trace],
    }
}

/// A judge's per-rule table from judge-eval, each rule live or not.
fn rules(e: &Eval, o: &RunnerOpts) -> Option<Part> {
    let (shown, t) = view(&e.rules, "rules", o);
    // judge-eval gives percents, fmt::pct takes ratios.
    let pct = |x: Option<f64>| pct(x.map(|x| x / 100.0));
    let rows = shown
        .iter()
        .map(|r| {
            Row::of(vec![
                Cell::new(&r.judge_rule),
                Cell::new(&r.verdicts.to_string()),
                Cell::new(&r.scored.to_string()),
                Cell::new(&pct(r.precision)),
                Cell::new(&pct(r.false_defer_pct)),
                live(r.live),
            ])
        })
        .collect();
    let none = Part::line(
        &format!("No verdicts under prompt {}.", dash(&e.prompt_sha)),
        Tone::Plain,
    );
    list(
        "rules",
        Table {
            cols: vec![
                Col::new("rule", "rule", false, 0),
                Col::new("calls", "calls", true, 4),
                Col::new("scored", "scored", true, 5),
                Col::new("precision", "prec", true, 2).named(),
                Col::new("false_defer", "false-defer", true, 3).named(),
                Col::new("live", "live", false, 1).named(),
            ],
            rows,
            empty: Some(Shown::note_kept("No verdicts under its current prompt.")),
            view: Some(t),
            ..Table::default()
        },
        Some(none),
    )
}

fn live(on: bool) -> Cell {
    if on {
        Cell::tone("yes", Tone::Ok)
    } else {
        Cell::tone("no", Tone::Dim)
    }
}

/// The lane's own block (`DETAIL=` in its conf): the dispatch judge's verdicts, the answer
/// judge's, intake's steps, or sentinel's watch count.
fn extras(x: &Extras, o: &RunnerOpts, now: i64) -> Option<Section> {
    let (id, name, count, tone, parts) = match x {
        Extras::None => return None,
        Extras::DispatchVerdicts { dispatch } => (
            "dispatch",
            "Dispatch judge",
            None,
            Tone::Plain,
            dispatch_parts(dispatch, now),
        ),
        Extras::AskJudge { judge } => (
            "judge",
            "Answer judge",
            None,
            Tone::Plain,
            judge_parts(judge, o, now),
        ),
        Extras::Ingest {
            counts_7d,
            steps,
            partial,
        } => (
            "intake",
            "Intake",
            None,
            Tone::Plain,
            ingest_parts(counts_7d, steps, *partial, o, now),
        ),
        // Every watch with what it checks, where and what to do is Alerts' Watches; here only the
        // count and the way there; `tripped` is hub-core's (runner::tripped).
        Extras::SentinelWatches { watches, tripped } => {
            let parts = tripped_tile(*tripped).into_iter().collect();
            (
                "watches",
                "Watches",
                Some(watches.len().to_string()),
                Tone::warn_if(*tripped > 0, Tone::Plain),
                parts,
            )
        }
    };
    Some(Section {
        id,
        head: counted_head(name, count, tone, None),
        parts,
    })
}

/// Intake's 7 days by step as tiles (a floor, `+`, when the read was partial), then its steps.
fn ingest_parts(
    counts_7d: &std::collections::BTreeMap<String, u32>,
    steps: &[Step],
    partial: bool,
    o: &RunnerOpts,
    now: i64,
) -> Vec<Part> {
    let floor = if partial { "+" } else { "" };
    let tiles = counts_7d
        .iter()
        .map(|(k, n)| Tile {
            label: Shown::name(k),
            value: Shown::note_kept(&n.to_string()),
            hue: "c1",
            sub: sub(&format!("in 7d{floor}")),
            ..Tile::default()
        })
        .collect::<Vec<_>>();
    let mut parts = vec![];
    if !tiles.is_empty() {
        parts.push(Part::Tiles { tiles });
    }
    parts.extend(steps_parts(steps, o, now));
    parts
}

/// A `tripped` warn tile, linking to Alerts' Watches, when any watch tripped.
fn tripped_tile(tripped: usize) -> Option<Part> {
    (tripped > 0).then(|| Part::Tiles {
        tiles: vec![Tile {
            tone: Tone::Warn,
            href: Some(Link::to(Kind::Section, "alerts/watches").href()),
            ..tile("tripped", &tripped.to_string(), "c-other", vec![])
        }],
    })
}

/// A dispatch verdict's tile hue: dispatched green, skipped grey, failed red.
fn verdict_hue(v: &str) -> &'static str {
    match v {
        "dispatch" => "b-done",
        "skip" => "c-other",
        "failed" | "error" => "b-needs",
        _ => "c1",
    }
}

/// The dispatch judge's day and week by verdict, the sessions it started and reaped and the
/// queue items it filled, then the verdicts the reader kept, newest first.
fn dispatch_parts(d: &Dispatch, now: i64) -> Vec<Part> {
    let tiles = dispatch_tiles(d);
    let mut parts = vec![Part::Tiles { tiles }];
    let total = d.table.as_ref().map_or(d.recent.len(), |t| t.total);
    if d.recent.is_empty() {
        parts.push(Part::line("No verdicts yet.", Tone::Plain));
        return parts;
    }
    let rows = d.recent.iter().map(|v| dispatch_row(v, now)).collect();
    parts.push(Part::table(Table {
        cols: table::phone_table::<Verdict>().roled(vec![
            Col::new("when", "when", true, 0),
            Col::new("project", "project", false, 1).capped(20),
            Col::new("owner", "owner", false, 5),
            Col::new("row", "row", false, 2).capped(50),
            Col::new("verdict", "verdict", false, 0).pill(),
            Col::new("tier", "tier", true, 3),
            Col::new("defined", "defined", false, 4),
            Col::new("reason", "reason", false, 6).flex(20),
        ]),
        rows,
        more: older(total.saturating_sub(d.recent.len())),
        ..Table::default()
    }));
    parts
}

/// The day by verdict (the week under it), then the sessions started and reaped and the queue
/// items filled in 24h.
fn dispatch_tiles(d: &Dispatch) -> Vec<Tile> {
    let floor = if d.partial { "+" } else { "" };
    let mut kinds: Vec<&String> = d.counts_7d.keys().chain(d.counts_24h.keys()).collect();
    kinds.sort();
    kinds.dedup();
    let mut tiles: Vec<Tile> = kinds
        .iter()
        .map(|k| Tile {
            label: Shown::name(k),
            value: Shown::note_kept(&d.counts_24h.get(*k).unwrap_or(&0).to_string()),
            hue: verdict_hue(k),
            sub: sub(&format!(
                "{}{floor} in 7d",
                d.counts_7d.get(*k).unwrap_or(&0)
            )),
            ..Tile::default()
        })
        .collect();
    for (verb, hue, what) in [
        ("started", "c1", "sessions, 24h"),
        ("reaped", "c3", "sessions, 24h"),
        ("filled", "c2", "queue items, 24h"),
    ] {
        let n = d.log_24h.get(verb).unwrap_or(&0).to_string();
        tiles.push(tile(verb, &n, hue, sub(what)));
    }
    tiles
}

/// One verdict: when, project, owner, row, verdict (its pill), tier, defined and why.
fn dispatch_row(v: &Verdict, now: i64) -> Row {
    let tone = match v.verdict.as_str() {
        "dispatch" => Tone::Ok,
        "failed" | "error" => Tone::Bad,
        "skip" => Tone::Dim,
        _ => Tone::Warn,
    };
    Row::of(vec![
        Cell::new(&clock(v.ts, now)),
        Cell::new(&v.project),
        Cell::new(dash(&v.owner)),
        Cell::new(&v.key),
        Cell::tone(&v.verdict, tone),
        Cell::new(&v.tier.map_or("-".into(), |t| format!("{t}"))),
        Cell::new(match v.clear {
            None => "-",
            Some(true) => "yes",
            Some(false) => "no",
        }),
        said(&v.reason, Tone::Dim),
    ])
}

/// judge-eval's numbers under the answer judge's current prompt (nothing is recounted here), its
/// cells by type and level, its week, then what it said on each ask and why.
fn judge_parts(j: &Judge, o: &RunnerOpts, now: i64) -> Vec<Part> {
    let prompt = dash(&j.prompt_sha);
    let prompt = if prompt == "-" { "none" } else { prompt };
    let tiles = vec![
        Tile::figure("Prompt", prompt, Tone::Plain),
        tile(
            "agree",
            &j.agree.to_string(),
            "b-done",
            sub(&j
                .precision
                .map_or("none scored".into(), |x| format!("{x}% precision"))),
        ),
        tile(
            "disagree",
            &j.disagree.to_string(),
            "b-needs",
            sub(&j.kappa.map_or(String::new(), |k| format!("kappa {k}"))),
        ),
        tile(
            "deferred",
            &j.deferred.to_string(),
            "c-other",
            sub("judge said: ask you"),
        ),
        tile(
            "pending",
            &j.pending.to_string(),
            "b-stalled",
            sub("judged, unanswered"),
        ),
        tile(
            "unscored",
            &j.unscored.to_string(),
            "c3",
            sub("free text, no option named"),
        ),
    ];
    let mut parts = vec![
        Part::Tiles { tiles },
        Part::Fold {
            fold: Fold::web("cells"),
            name: Shown::note_kept(
                "By type and level (self, repo, fleet), under the current prompt",
            ),
            parts: cells(j, prompt, o).into_iter().collect(),
        },
        Part::Tiles {
            tiles: vec![
                Tile::figure("Answered 7d", &share(j.week.live_pct), Tone::Plain),
                Tile::figure("Would answer 7d", &share(j.week.coverage), Tone::Plain),
                Tile::figure("Right 7d", &share(j.week.precision), Tone::Plain),
            ],
        },
    ];
    parts.push(verdicts(j, now));
    parts
}

/// The answer judge per type and impact level, judge-eval's cells under its current prompt. A
/// live cell's scored count is the answers the human reviewed (audited); silence scores nothing.
fn cells(j: &Judge, prompt: &str, o: &RunnerOpts) -> Option<Part> {
    let (shown, t) = view(&j.cells, "cells", o);
    let rows = shown
        .iter()
        .map(|c| {
            let prec = match (c.precision, c.precision_lo, c.precision_hi) {
                (Some(x), Some(lo), Some(hi)) => format!("{x}% [{lo}-{hi}]"),
                (x, _, _) => share(x),
            };
            Row::of(vec![
                Cell::new(if c.kind.is_empty() {
                    "(no type)"
                } else {
                    &c.kind
                }),
                Cell::new(dash(&c.level)),
                Cell::new(&c.verdicts.to_string()),
                Cell::new(&c.scored.to_string()),
                Cell::new(&prec),
                Cell::new(&c.pending.to_string()),
                live(c.live),
                Cell::new(&c.audited.to_string()),
                Cell::new(&share(c.level_raised_pct)),
            ])
        })
        .collect();
    let none = Part::line(&format!("No verdicts under prompt {prompt}."), Tone::Plain);
    list(
        "cells",
        Table {
            cols: vec![
                Col::new("type", "type", false, 0),
                Col::new("level", "level", false, 0),
                Col::new("verdicts", "verdicts", true, 5),
                Col::new("scored", "scored", true, 2),
                Col::new("precision", "precision [95%]", true, 1).named(),
                Col::new("pending", "pending", true, 6),
                Col::new("live", "live", false, 3).named(),
                Col::new("audited", "audited", true, 4),
                Col::new("raised", "raised", true, 7),
            ],
            rows,
            empty: Some(Shown::note_kept("No verdicts under its current prompt.")),
            view: Some(t),
            ..Table::default()
        },
        Some(none),
    )
}

/// What the judge said on each ask and why: the page of them the server kept under the `v` view
/// (`Judge::view`); a reader that kept none of its own shows the newest `PAGE_ROWS`.
fn verdicts(j: &Judge, now: i64) -> Part {
    let (shown, t): (Vec<&AskVerdict>, Summary) = match &j.table {
        Some(t) => (j.verdicts.iter().collect(), t.clone()),
        None => {
            let (mut s, mut t) = View::default().summary(&j.verdicts);
            table::page(&mut s, &mut t, 1, PAGE_ROWS);
            (s, t)
        }
    };
    let rows = shown
        .iter()
        .map(|x| {
            let judge = Run::new(x.judge.text(), Tone::Dim);
            Row::of(vec![
                Cell::new(&x.at.map_or("-".into(), |t| clock(t, now))),
                Cell::new(&x.project),
                Cell::new(x.ask_type()),
                Cell {
                    more: (!x.judge.is_empty()).then_some(judge).into_iter().collect(),
                    ..Cell::new(&x.state)
                },
                said(&x.question, Tone::Plain),
                Cell {
                    tip: Some(Shown::note_kept(&why(x))),
                    ..Cell::tone(&why(x), Tone::Dim)
                },
                said(
                    &x.you,
                    if x.score == "wrong" {
                        Tone::Bad
                    } else {
                        Tone::Plain
                    },
                ),
            ])
        })
        .collect();
    Part::table(Table {
        pre: VERDICTS_PRE,
        id: VERDICTS_ID,
        hint: "search",
        cols: vec![
            Col::new("when", "when", true, 0),
            Col::new("project", "project", false, 4).capped(20),
            Col::new("type", "type", false, 3).capped(20),
            Col::new("said", "said", false, 1),
            Col::new("question", "question", false, 5)
                .capped(40)
                .clamped(20),
            Col::new("why", "why", false, 6).clamped(20),
            Col::new("you", "you", false, 2).capped(16).named(),
        ],
        rows,
        empty: Some(Shown::note_kept("No verdicts yet.")),
        view: Some(t),
        ..Table::default()
    })
}

/// The rule behind the call, the quote that decided it, then the judge's reason.
fn why(x: &AskVerdict) -> String {
    let rule = if x.judge_rule.is_empty() || x.judge_rule == x.kind {
        String::new()
    } else {
        format!("{}: ", x.judge_rule)
    };
    if x.evidence.is_empty() {
        format!("{rule}{}", x.reason.full())
    } else {
        format!("{rule}\"{}\" {}", x.evidence.full(), x.reason.full())
    }
}

/// Intake's steps of the week, folded, and the way to every one on Log when the page holds fewer.
fn steps_parts(steps: &[Step], o: &RunnerOpts, now: i64) -> Vec<Part> {
    let (shown, mut t) = view(steps, "steps", o);
    t.drawn_as(&STEPS);
    let (total, kept) = (t.total, shown.len());
    let rows = shown.iter().map(|s| step_row(s, now)).collect();
    let Some(table) = list(
        "steps",
        Table {
            cols: vec![
                Col::new("when", "when", true, 0),
                Col::new("action", "action", false, 0),
                Col::new("project", "from -> to", false, 2),
                Col::new("line", "line", false, 1).flex(16),
                Col::new("why", "why", false, 3).capped(30),
                Col::new("by", "by", false, 4),
            ],
            rows,
            empty: Some(Shown::note_kept("No intake step in 7 days.")),
            view: Some(t),
            ..Table::default()
        },
        None,
    ) else {
        return vec![Part::line("No intake step in 7 days.", Tone::Plain)];
    };
    let mut out = vec![Part::Fold {
        fold: Fold::web("steps"),
        name: Shown::note_kept(&format!("Intake steps in 7 days ({total})")),
        parts: vec![table],
    }];
    if total > kept {
        let log = Link::to(Kind::Section, "log/actions").href();
        out.push(Part::Line {
            runs: vec![Run::link(
                "all on Log",
                format!("{log}?q=source:ingest&hours=168"),
            )],
        });
    }
    out
}

/// One intake step: when, its action (amber when left or refused) and id, from and to, the line
/// and the row it became, why, and its writer. The id and the row it became open the task page.
fn step_row(s: &Step, now: i64) -> Row {
    let to = if s.to.is_empty() || s.to == s.from {
        String::new()
    } else {
        format!(" -> {}", s.to)
    };
    let task = |text: &str| Run {
        href: s
            .id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(|id| Link::to(Kind::Row, id).href()),
        ..Run::new(text, Tone::Dim)
    };
    let row = s
        .row
        .as_ref()
        .filter(|r| r.full() != s.text.full())
        .map(|r| task(&format!("=> {}", r.text())));
    let warm = matches!(s.verb.as_str(), "left" | "refused");
    Row::of(vec![
        Cell::new(&super::ts(&s.ts).map_or("-".into(), |x| clock(x, now))),
        Cell {
            more: s.id.as_deref().map(task).into_iter().collect(),
            ..Cell::tone(&s.verb, Tone::warn_if(warm, Tone::Plain))
        },
        Cell::tone(&format!("{}{to}", s.from), Tone::Dim),
        Cell {
            more: row.into_iter().collect(),
            ..said(&s.text, Tone::Plain)
        },
        s.why
            .as_ref()
            .map_or_else(|| Cell::new(""), |w| said(w, Tone::Dim)),
        Cell::tone(dash(&s.by), Tone::Dim),
    ])
}

/// Its conf, a line a setting, then, folded, its instructions (`judge-eval prompts <name>` as it
/// prints: the CLI's and the hub's text, so banners, conf lines and grep lines stay as they are).
fn conf(r: &Runner) -> Section {
    let mut parts = vec![];
    if r.conf.is_empty() {
        parts.push(Part::line("Empty.", Tone::Plain));
    } else {
        // Folded: a conf runs to 20 lines and more, which held the web's page past its height.
        parts.push(Part::Fold {
            fold: Fold::web("conf"),
            name: Shown::note_kept(&format!("{} settings", r.conf.len())),
            parts: vec![Part::table(Table {
                cols: vec![
                    Col::new("key", "key", false, 0).lead(),
                    Col::new("value", "value", false, 0).flex(20),
                ],
                rows: r
                    .conf
                    .iter()
                    .map(|c| Row::of(vec![Cell::new(&c.key), Cell::tone(&c.setting, Tone::Dim)]))
                    .collect(),
                ..Table::default()
            })],
        });
    }
    if !r.prompt_md.is_empty() {
        parts.push(Part::Fold {
            fold: Fold::web("instructions"),
            name: Shown::note_kept("Instructions"),
            parts: vec![
                Part::line(
                    &format!(
                        "judge-eval prompts {}: its prompt files, schema and the gates it is held to",
                        r.runner
                    ),
                    Tone::Plain,
                ),
                Part::Pre {
                    text: r.prompt_md.clone(),
                },
            ],
        });
    }
    Section {
        id: "conf",
        head: counted_head(
            "Conf",
            None,
            Tone::Plain,
            Some(&format!("~/.config/agentctl/agents/{}.conf", r.runner)),
        ),
        parts,
    }
}

#[cfg(test)]
mod tests;
