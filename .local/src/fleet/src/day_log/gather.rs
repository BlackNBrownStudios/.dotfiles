//! The gather of a day's record: the PR store, the fleet state document, fleet-bench, agent-usage,
//! agent-hold, hub-figure, the shepherd's watch log and the queue ledger, joined into one record that
//! `enrich` then adds `work`, `agents` and `ci` to. A source that cannot be read keeps the previous
//! record's value and is named in `.unreadable`. Deterministic, no model.

use super::{epoch, local, run, settings};
use agent_core::caller::base;
use agent_core::seglog::{by_stamp, Log, WATCH_STAMP};
use fleet_base::json::{self, text, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The command of setting `var` with `args` after it, run to its end; `None` when it could not start.
fn ask(var: &str, args: &[&str]) -> Option<super::Ran> {
    run(&super::seam(var, args).ok()?, b"").ok()
}

/// Its stdout, whatever its exit code.
fn said(var: &str, args: &[&str]) -> String {
    ask(var, args).map_or_else(String::new, |r| r.text().into_owned())
}

/// Its stdout when it exited 0.
fn answered(var: &str, args: &[&str]) -> Option<String> {
    ask(var, args)
        .filter(|r| r.code == 0)
        .map(|r| r.text().into_owned())
}

/// A command's line without its newline, null for none.
fn line_or_null(said: &str) -> Value {
    match said.strip_suffix('\n').unwrap_or(said) {
        "" => Value::Null,
        line => text(line),
    }
}

/// A session's window name: its target with no tmux session before it and no `:1` after.
fn window(target: &str) -> &str {
    let t = target.split_once('/').map_or(target, |(_, t)| t);
    t.strip_suffix(":1").unwrap_or(t)
}

/// The logins whose PRs count, lowercased: the gh one, which is also the Forgejo one, and the
/// authors file's. `None` when either is unreadable: the gh login alone would drop the workers' PRs
/// unmarked.
fn authors() -> Option<Vec<String>> {
    let mut own = fleet_base::var("DAYLOG_AUTHOR");
    if own.is_empty() {
        let got = fleet_base::output(std::process::Command::new("gh").args([
            "config",
            "get",
            "-h",
            "github.com",
            "user",
        ]));
        own = String::from_utf8_lossy(&got.ok()?.stdout)
            .trim_end()
            .to_string();
    }
    if own.is_empty() {
        return None;
    }
    let file = std::fs::read_to_string(settings::get("DAYLOG_AUTHORS")).ok()?;
    let mut out = vec![own.to_lowercase()];
    out.extend(
        file.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_lowercase),
    );
    Some(out)
}

/// The fleet's PRs from the PR store (`schedules-sync prs all <args>`), merged ones within `bounds`
/// when given; `None` when the store cannot be read. The repos it names stale are added to `stale`.
fn store_prs(
    authors: Option<&[String]>,
    args: &[&str],
    bounds: Option<(i64, i64)>,
    stale: &mut Vec<String>,
) -> Option<Vec<Value>> {
    let authors = authors?;
    let mut argv = vec![settings::get("SCHEDULES_SYNC"), "prs".into(), "all".into()];
    argv.extend(args.iter().map(|a| a.to_string()));
    let got = run(&argv, b"").ok()?;
    // 1 is a store that answered with a stale repo, one a line, its name first.
    if got.code == 1 {
        stale.extend(
            got.err
                .lines()
                .map(|l| l.split(':').next().unwrap_or(l).to_string()),
        );
    }
    if !matches!(got.code, 0 | 1) || got.out.is_empty() {
        return None;
    }
    let Value::Arr(rows) = json::parse(&got.text())? else {
        return None;
    };
    let mine = |pr: &&Value| authors.contains(&json::field(pr, "author").to_lowercase());
    let inside = |pr: &&Value| {
        bounds.is_none_or(|(from, to)| {
            let t = epoch(json::field(pr, "merged_at")).unwrap_or(-1.0);
            t >= from as f64 && t < to as f64
        })
    };
    let shape = |pr: &Value| {
        let repo = Value::obj(vec![("name", text(base(json::field(pr, "repo"))))]);
        Value::obj(vec![
            ("number", pr.at("number").clone()),
            ("title", pr.at("title").clone()),
            ("url", pr.at("url").clone()),
            ("repository", repo),
            ("closedAt", pr.at("merged_at").clone()),
            ("createdAt", pr.at("created_at").clone()),
            ("updatedAt", pr.at("updated_at").clone()),
            ("isDraft", pr.at("draft").clone()),
        ])
    };
    Some(rows.iter().filter(mine).filter(inside).map(shape).collect())
}

/// `<repo>#<number>` of a ledger word `<owner>/<repo>#<number>`.
fn pr_key(word: &str) -> Option<String> {
    let (owner, rest) = word.split_once('/')?;
    let (repo, number) = rest.split_once('#')?;
    let plain = |s: &str| !s.is_empty() && !s.contains(['#', '/', ' ']);
    let digits = !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit());
    (plain(owner) && plain(repo) && digits).then(|| format!("{repo}#{number}"))
}

/// The work item that landed each PR, from the queue; `None` when it cannot be read.
fn ledger(day: &str) -> Option<Value> {
    let got = answered(
        "DAYLOG_QUEUE_CMD",
        &["list", "--json", "--state", "all", "--since", day],
    )?;
    let mut out = Value::Obj(Vec::new());
    for item in json::slurp(&got, "agent-queue list").ok()? {
        for word in item.at("pr").text().split(' ') {
            if let Some(key) = pr_key(word) {
                let credit = Value::obj(vec![
                    ("item", item.at("slug").clone()),
                    ("area", item.or("area", &Value::Null).clone()),
                ]);
                out.put(&key, credit);
            }
        }
    }
    Some(out)
}

/// The areas file: `scope,scope Group name` and `@repo Area name` lines.
#[derive(Default)]
pub(super) struct Groups {
    scopes: BTreeMap<String, String>,
    repos: BTreeMap<String, String>,
}

impl Groups {
    pub(super) fn read(file: &str) -> Groups {
        let mut out = Groups::default();
        for line in file.lines() {
            let mut words = line.split_whitespace();
            let Some(key) = words.next().filter(|k| !k.starts_with('#')) else {
                continue;
            };
            let name = words.collect::<Vec<_>>().join(" ");
            match key.strip_prefix('@') {
                Some(repo) => {
                    out.repos.insert(repo.into(), name);
                }
                None => {
                    let scopes = key.split(',').map(|s| (s.to_string(), name.clone()));
                    out.scopes.extend(scopes);
                }
            }
        }
        out
    }

    fn scope<'a>(&'a self, key: &'a str) -> &'a str {
        self.scopes.get(key).map_or(key, String::as_str)
    }

    fn repo<'a>(&'a self, key: &'a str) -> &'a str {
        self.repos.get(key).map_or(key, String::as_str)
    }

    /// The area of a session whose directory is `dir`: the longest repo key that is the directory,
    /// or the start of its worktree's name (`<repo>-<slug>`).
    fn area_of(&self, dir: &str) -> Option<&str> {
        let fits = |key: &str| {
            let bare = key.strip_prefix('.').unwrap_or(key);
            dir == key || dir == bare || dir.starts_with(&format!("{bare}-"))
        };
        self.repos
            .iter()
            .filter(|(k, _)| fits(k))
            .max_by_key(|(k, _)| k.chars().count())
            .map(|(_, v)| v.as_str())
    }
}

/// A title's conventional scope, else its type, else `other`.
fn scope(title: &str) -> &str {
    let kind_end = title
        .find(|c: char| !c.is_ascii_lowercase())
        .unwrap_or(title.len());
    let (kind, mut rest) = title.split_at(kind_end);
    let mut scope = None;
    if let Some(inner) = rest.strip_prefix('(') {
        let end = inner.find([')', ',']).unwrap_or(inner.len());
        if let Some(close) = inner.find(')').filter(|_| end > 0) {
            scope = Some(&inner[..end]);
            rest = &inner[close + 1..];
        }
    }
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    if kind.is_empty() || !rest.starts_with(':') {
        return "other";
    }
    scope.unwrap_or(kind)
}

/// What is read only while the day is today.
pub(super) struct Live {
    open: Option<Vec<Value>>,
    state: Value,
    headline: Option<String>,
    bench: Vec<Value>,
    holds: Vec<Value>,
    unity_runs: Value,
    questions: String,
    sessions: Value,
    done: Value,
}

/// A record's field and the hub-core figure it is read from.
type Figure = (&'static str, &'static str);
const SESSION_FIGURES: [Figure; 7] = [
    ("headline", "sessions_headline"),
    ("working", "sessions_working"),
    ("need_you", "sessions_need_you"),
    ("stalled", "sessions_stalled"),
    ("ready_to_close", "sessions_ready_to_close"),
    ("chat", "sessions_chat"),
    ("other", "sessions_other"),
];
const DONE_FIGURES: [Figure; 2] = [("shipped", "done_headline"), ("checks", "done_checks")];

/// The figures that could be read, as an object by field: one that cannot be is left out,
/// never counted from the state document here.
fn figures(of: &[Figure]) -> Value {
    let mut out = Value::Obj(Vec::new());
    for (field, figure) in of {
        let Some(got) = answered("DAYLOG_NEEDS_CMD", &[figure]) else {
            continue;
        };
        // A command that answers with nothing has said null, not failed.
        match got.trim() {
            "" => out.put(field, Value::Null),
            t => {
                if let Some(v) = json::parse(t) {
                    out.put(field, v);
                }
            }
        }
    }
    out
}

impl Live {
    fn read(authors: Option<&[String]>, stale: &mut Vec<String>) -> Live {
        let open = store_prs(authors, &["--state", "open"], None, stale);
        let state = super::load(settings::get("DAYLOG_STATE"));
        let headline = answered("DAYLOG_BENCH_CMD", &["headline"])
            .map(|t| t.strip_suffix('\n').unwrap_or(&t).to_string());
        let bench = answered("DAYLOG_BENCH_CMD", &["sessions", "--json"])
            .and_then(|t| json::slurp(&t, "fleet-bench sessions").ok())
            .map_or_else(Vec::new, |v| v.into_iter().take(8).collect());
        let holds = said("DAYLOG_HOLD_CMD", &["list"])
            .lines()
            .map(|line| {
                let mut f = line.split('\t').map(text);
                let mut next = || f.next().unwrap_or(Value::Null);
                Value::obj(vec![
                    ("resource", next()),
                    ("since", next()),
                    ("by", next()),
                    ("reason", next()),
                ])
            })
            .collect();
        let unity = answered("DAYLOG_UNITY_CMD", &[]).unwrap_or_default();
        // "?" when Home cannot be read, never a count made up from the rows listed below it
        // (dashboards rule 6).
        let questions = said("DAYLOG_NEEDS_CMD", &["needs_question"]);
        let questions = match questions.trim_end_matches('\n') {
            "" => "?".to_string(),
            q => q.to_string(),
        };
        let sessions = figures(&SESSION_FIGURES);
        // Shipped (the headline) and Checks are the Done today card's (queue items closed today), never this tool's
        // merged PRs; one that cannot be read is left out and prints "?".
        let done = figures(&DONE_FIGURES);
        Live {
            open,
            state,
            headline,
            bench,
            holds,
            unity_runs: json::tonumber(unity.trim()).unwrap_or(Value::Num(0.0)),
            questions,
            sessions,
            done,
        }
    }
}

/// The day's spend by project from `agent-usage fleet-cost`, with a TOTAL row; empty when it cannot
/// be read.
fn usage(start: i64, end: i64) -> Value {
    let since = fleet_base::clock::local_is(start);
    let before = fleet_base::clock::local_is(end);
    let mut args = vec!["fleet-cost", "--since", since.as_str()];
    if end < settings::now() {
        args.extend(["--before", before.as_str()]);
    }
    args.push("--json");
    let report = answered("DAYLOG_USAGE_CMD", &args).and_then(|t| json::parse(&t));
    report.map_or_else(|| Value::Arr(Vec::new()), |r| spend_rows(&r))
}

/// The usage rows of a fleet-cost report: the projects, the dearest first, what no session holds,
/// and the total.
pub(super) fn spend_rows(report: &Value) -> Value {
    let total = report.at("total");
    let row = |project: &str, v: &Value| {
        Value::obj(vec![
            ("project", text(project)),
            ("sessions", v.at("sessions").clone()),
            ("tokens", v.at("tokens").clone()),
            ("cost_usd", v.at("usd").clone()),
        ])
    };
    let rows: Vec<Value> = report
        .at("by_project")
        .entries()
        .iter()
        .map(|(project, v)| row(project, v))
        .collect();
    let mut rows = json::sort_by(rows, |r| Value::Num(-r.at("cost_usd").f()));
    if total.at("unattributed").f() > 0.0 {
        rows.push(Value::obj(vec![
            ("project", text("(no session)")),
            ("sessions", Value::Num(0.0)),
            ("tokens", Value::Num(0.0)),
            ("cost_usd", total.at("unattributed").clone()),
        ]));
    }
    let mut sum = row("TOTAL", total);
    sum.put("cash_usd", total.at("cash").clone());
    sum.put("burn_usd", total.at("burn").clone());
    rows.push(sum);
    Value::Arr(rows)
}

/// Everything the record is built from.
pub(super) struct Inputs {
    pub day: String,
    pub gathered_at: String,
    pub prev: Value,
    pub merged: Option<Vec<Value>>,
    pub live: Option<Live>,
    pub stale: Vec<String>,
    pub ledger: Option<Value>,
    pub groups: Groups,
    pub usage: Value,
    pub tokens: Value,
    /// The rule register's line for the day: null for no gate added, `None` when unreadable.
    pub gates: Option<Value>,
    pub timeline: Vec<Value>,
}

/// The record of the sources read, before `enrich`.
pub(super) fn build(mut i: Inputs, project: impl Fn(&str) -> String) -> Value {
    i.stale.sort();
    i.stale.dedup();
    let prev = &i.prev;
    let live = i.live.as_ref();
    let unreadable = unreadable(&i);
    let merged = merged_list(&i, &project);
    let state = live.map(|l| &l.state).filter(|s| s.truthy());
    let open = open_list(&i, state, &project);
    let next = match state {
        Some(s) => next_rows(s, &i.groups),
        None => prev.at("next").clone(),
    };
    let waiting = match (state, live) {
        (Some(s), Some(l)) => waiting(s, &l.questions),
        _ => prev.at("waiting").clone(),
    };
    let done = live.map_or_else(|| prev.at("done").clone(), |l| l.done.clone());
    let bench = match live.and_then(|l| l.headline.as_ref().map(|h| (l, h))) {
        Some((l, headline)) => Value::obj(vec![
            ("headline", text(headline)),
            ("sessions", Value::Arr(l.bench.clone())),
        ]),
        None => prev.at("bench").clone(),
    };
    let tokens = match &i.tokens {
        v if v.truthy() => v.clone(),
        _ => prev.at("tokens").clone(),
    };
    let gates = i.gates.unwrap_or_else(|| prev.at("gates").clone());
    let timeline = match i.timeline.is_empty() {
        false => Value::Arr(i.timeline),
        true => prev.or("timeline", &Value::Arr(Vec::new())).clone(),
    };

    Value::obj(vec![
        ("schema", Value::Num(2.0)),
        ("date", Value::Str(i.day)),
        ("live", Value::Bool(live.is_some())),
        ("gathered_at", Value::Str(i.gathered_at)),
        ("unreadable", unreadable),
        ("merged", merged),
        ("open", open),
        ("next", next),
        ("waiting", waiting),
        ("fleet", fleet(live, prev)),
        ("done", done),
        ("bench", bench),
        ("usage", i.usage),
        ("tokens", tokens),
        ("gates", gates),
        ("timeline", timeline),
    ])
}

/// The sources this pass could not read, named.
fn unreadable(i: &Inputs) -> Value {
    let live = i.live.as_ref();
    let mut out = Vec::new();
    let mut name = |gone: bool, what: &str| {
        if gone {
            out.push(text(what));
        }
    };
    name(i.merged.is_none(), "PR store merged");
    let stale = i.stale.join(",");
    name(!stale.is_empty(), &format!("PR store stale: {stale}"));
    name(i.ledger.is_none(), "queue ledger");
    name(live.is_some_and(|l| l.open.is_none()), "PR store open");
    name(live.is_some_and(|l| !l.state.truthy()), "fleet state");
    name(live.is_some_and(|l| l.questions == "?"), "Needs you figure");
    name(
        live.is_some_and(|l| l.sessions.len() < SESSION_FIGURES.len() as f64),
        "Sessions figure",
    );
    name(
        live.is_some_and(|l| l.done.len() < DONE_FIGURES.len() as f64),
        "Done figure",
    );
    name(i.gates.is_none(), "gate register");
    Value::Arr(out)
}

/// `<repo>#<number>` of a record's PR row.
fn row_key(pr: &Value) -> String {
    format!("{}#{}", pr.at("repo").text(), pr.at("number").text())
}

/// The day's merged PRs with their items; a repo the store holds stale keeps its last rows.
fn merged_list(i: &Inputs, project: &impl Fn(&str) -> String) -> Value {
    let prev = &i.prev;
    let Some(found) = &i.merged else {
        return prev.or("merged", &Value::Arr(Vec::new())).clone();
    };
    // A pass that cannot read the ledger keeps the credits its last record held.
    let by = i.ledger.clone().unwrap_or_else(|| {
        let mut kept = Value::Obj(Vec::new());
        for pr in prev.at("merged").items() {
            if pr.at("by").truthy() {
                let key = row_key(pr);
                kept.put(&key, Value::obj(vec![("item", pr.at("by").clone())]));
            }
        }
        kept
    });
    let mut rows: Vec<Value> = found
        .iter()
        .map(|pr| merged_row(pr, &by, &i.groups, project))
        .collect();
    let stale_repos: Vec<&str> = i.stale.iter().map(|s| base(s)).collect();
    rows.extend(
        prev.at("merged")
            .items()
            .iter()
            .filter(|p| stale_repos.contains(&json::field(p, "repo")))
            .cloned(),
    );
    let key = |r: &Value| text(&row_key(r));
    let one: Vec<Value> = json::group_by(rows, key)
        .into_iter()
        .filter_map(|g| g.into_iter().next())
        .collect();
    Value::Arr(json::sort_by(one, |r| r.at("merged_at").clone()))
}

/// The open PRs, the latest updated first; the last record's when they are not read.
fn open_list(i: &Inputs, state: Option<&Value>, project: &impl Fn(&str) -> String) -> Value {
    let Some(found) = i.live.as_ref().and_then(|l| l.open.as_ref()) else {
        return i.prev.at("open").clone();
    };
    let sessions = state.map_or(&[][..], |s| s.at("sessions").items());
    let rows: Vec<Value> = found
        .iter()
        .map(|pr| open_row(pr, sessions, &i.groups, project))
        .collect();
    let mut rows = json::sort_by(rows, |r| r.at("updated_at").clone());
    rows.reverse();
    Value::Arr(rows)
}

fn fleet(live: Option<&Live>, prev: &Value) -> Value {
    match live {
        Some(l) => Value::obj(vec![
            ("sessions", l.sessions.clone()),
            ("holds", Value::Arr(l.holds.clone())),
            ("unity_runs", l.unity_runs.clone()),
        ]),
        None => prev.at("fleet").clone(),
    }
}

/// The columns a merged and an open PR's row both start with.
fn pr_cells(
    pr: &Value,
    repo: &str,
    project: &impl Fn(&str) -> String,
) -> Vec<(&'static str, Value)> {
    vec![
        ("repo", text(repo)),
        ("project", Value::Str(project(repo))),
        ("number", pr.at("number").clone()),
        ("title", pr.at("title").clone()),
        ("url", pr.at("url").clone()),
    ]
}

fn merged_row(pr: &Value, by: &Value, groups: &Groups, project: &impl Fn(&str) -> String) -> Value {
    let repo = json::field(pr.at("repository"), "name");
    let item = by.at(&format!("{repo}#{}", pr.at("number").text()));
    let sc = match item.at("area") {
        v if v.truthy() => v.text(),
        _ => scope(json::field(pr, "title")).to_string(),
    };
    let mut row = pr_cells(pr, repo, project);
    row.extend([
        ("merged_at", pr.at("closedAt").clone()),
        ("scope", text(&sc)),
        ("group", text(groups.scope(&sc))),
        ("area", text(groups.repo(repo))),
        ("by", item.at("item").clone()),
    ]);
    Value::obj(row)
}

fn open_row(
    pr: &Value,
    sessions: &[Value],
    groups: &Groups,
    project: &impl Fn(&str) -> String,
) -> Value {
    let repo = json::field(pr.at("repository"), "name");
    let number = pr.at("number").text();
    let worktree = format!("{repo}-");
    let holder = sessions.iter().find(|s| {
        let dir = base(json::field(s, "cwd"));
        s.at("pr").as_str() == Some(number.as_str()) && (dir == repo || dir.starts_with(&worktree))
    });
    let who = holder.map_or(Value::Null, |s| {
        let t = window(json::field(s, "target"));
        match t.strip_prefix(&worktree).unwrap_or(t) {
            "" => text(t),
            slug => text(slug),
        }
    });
    let mut row = pr_cells(pr, repo, project);
    row.extend([
        ("created_at", pr.at("createdAt").clone()),
        ("updated_at", pr.at("updatedAt").clone()),
        ("draft", pr.at("isDraft").clone()),
        ("area", text(groups.repo(repo))),
        (
            "ci",
            holder.map_or(Value::Null, |s| s.or("ci", &Value::Null).clone()),
        ),
        ("by", who),
    ]);
    Value::obj(row)
}

/// Every unfinished session with a plan phase left.
fn next_rows(state: &Value, groups: &Groups) -> Value {
    let rows = state
        .at("sessions")
        .items()
        .iter()
        .filter(|s| {
            let phase = s.at("next_phase");
            s.at("finished") != &Value::Bool(true) && phase.truthy() && phase.as_str() != Some("-")
        })
        .map(|s| {
            let dir = base(json::field(s, "cwd"));
            let area = match groups.area_of(dir) {
                Some(a) => text(a),
                None => s.or("project", &text(dir)).clone(),
            };
            Value::obj(vec![
                ("area", area),
                ("project", s.at("project").clone()),
                ("who", text(window(json::field(s, "target")))),
                ("phase", s.at("next_phase").clone()),
                ("done", s.at("phases_done").clone()),
                ("total", s.at("phases_total").clone()),
            ])
        })
        .collect();
    Value::Arr(rows)
}

fn waiting(state: &Value, questions: &str) -> Value {
    let main = state
        .at("main")
        .items()
        .iter()
        .map(|m| m.fields(&["repo", "reason"]))
        .collect();
    let needs = state
        .at("sessions")
        .items()
        .iter()
        .filter(|s| s.at("bucket").as_str() == Some("NEEDS"))
        .map(|s| {
            Value::obj(vec![
                ("who", text(window(json::field(s, "target")))),
                ("reason", s.at("reason").clone()),
                ("idle_min", s.at("idle_min").clone()),
            ])
        })
        .collect();
    let asks: Vec<Value> = state
        .at("asks")
        .items()
        .iter()
        .map(|a| a.fields(&["id", "project", "kind", "question", "created"]))
        .collect();
    let mut asks = json::sort_by(asks, |a| a.at("created").clone());
    asks.reverse();
    Value::obj(vec![
        ("main", Value::Arr(main)),
        ("needs", Value::Arr(needs)),
        ("asks", Value::Arr(asks)),
        ("questions", text(questions)),
    ])
}

/// The last 50 lines the shepherd logged on `day` in `log`, over every machine.
pub(super) fn timeline(log: &Path, day: &str) -> Vec<Value> {
    let log = Log::at(log).and_then(|l| l.read()).unwrap_or_default();
    let lead = format!("{day} ");
    let of_day = log.lines().filter(|l| l.starts_with(&lead));
    let lines = by_stamp(of_day, WATCH_STAMP);
    let older = lines.len().saturating_sub(50);
    lines[older..].iter().copied().map(text).collect()
}

/// The record of `day` from every source, over the previous one at `prev`.
pub(super) fn record(day: &str, prev: Value) -> Result<Value, String> {
    let (start, end) = (local(day, 0, "00:00")?, local(day, 1, "00:00")?);
    let authors = authors();
    let authors = authors.as_deref();
    let mut stale = Vec::new();
    let since = fleet_base::clock::utc_z(start);
    let merged = store_prs(
        authors,
        &["--state", "merged", "--since", &since],
        Some((start, end)),
        &mut stale,
    );
    let live = (day == settings::today()).then(|| Live::read(authors, &mut stale));
    let tokens = line_or_null(&said(
        "DAYLOG_USAGE_CMD",
        &["tokens", "line", "--date", day],
    ));
    // The gates agents added that day and whether the human asked (the rule register).
    let gates = answered(
        "DAYLOG_BENCH_CMD",
        &["rules", "--new", "--since", day, "--until", day, "--line"],
    )
    .map(|t| line_or_null(&t));
    let now = settings::now();
    let inputs = Inputs {
        day: day.to_string(),
        gathered_at: fleet_base::clock::local_iso(now),
        prev,
        merged,
        live,
        stale,
        ledger: ledger(day),
        groups: Groups::read(
            &std::fs::read_to_string(settings::get("DAYLOG_GROUPS")).unwrap_or_default(),
        ),
        usage: usage(start, end),
        tokens,
        gates,
        timeline: timeline(Path::new(&settings::get("DAYLOG_WATCH_LOG")), day),
    };
    // The project each PR's repo belongs to (the project registry), merged and open alike.
    Ok(build(inputs, project_map::canonical))
}
