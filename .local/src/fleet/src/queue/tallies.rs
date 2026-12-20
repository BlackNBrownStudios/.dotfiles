//! The small read verbs over the queue, native:
//!
//! - `mix [--json]`: each class of service (classes.json, on or off), its share, its `projects` (fleet-dispatch's
//!   project floor reads them), its runnable items (queued, no hold: what admission counts), its items started in
//!   window_days and that as a percent of every class's, and `starved`, each class with runnable items and none
//!   started in starve_days; fleet-bench pipeline shows it and `pipeline --check mix` trips on a starved class. The
//!   started items are read without the lock (order.rs class_of and started_counts over items::heads_of): an item
//!   moves by a rename and a write rewrites it by one, so a race miscounts one item at worst, and a second lock wait
//!   per listing doubled every list's wait under load (2026-11-18). The class config comes through the entry's
//!   `glue class-cfg --mix` (glue.rs), which lays the settings overlay over the file; a config the mix cannot
//!   read is refused, naming the file.
//! - `admission [--json | --exemptions]`: the queued items that can start now (no hold), the adds sent to the board
//!   in the last queue.AQ_HELD_DAYS days, each counted once however often its filer retried, and the land steps let
//!   in as work under way (admit.rs counts); --exemptions prints the exemption table (admission.json, the only list
//!   of what skips a check, QUEUE.md "Admission").
//! - `overlaps [--self <slug>]... <row id>...`: owners.rs overlaps, what `notes ptask add` asks of the rows a new
//!   row is like (notes project_tasks/overlap.rs, ar-7421). Never an overlap: a --self item or AQ_OVERLAP_SELF (the
//!   item filing), and any item of their plan or of AQ_OVERLAP_PLAN (the plan of an add --plan phase filing): one
//!   plan's phases share words by design. A queue it cannot read exits non-zero, which notes warns on.
//! - `owner-check [--self <slug>] [--self-file <path>] [--land-steps] [--twin] [--all] [--cause <id>] [--pr <ref>]
//!   [--row <board>:<id>]...`: the first live item other than --self (and the file at --self-file) that owns
//!   the cause, the PR or a row by owners.rs's rule, exit 3; the board door refuses an automated filing on 3, so
//!   one red or one PR has one live item and no second row (notes project_tasks/intake.rs, ar-9810). With
//!   --land-steps a land step owns the PR it names; with --twin --self stays parked on the PR, so a review item
//!   queued after it owns none (owners.rs `Ask`); with --all every owner of every ask prints, PR owners in
//!   owners.rs `rank` order, each line `<value> <slug> <state> <step> <session> <host>` (tabs, `-` for none), its
//!   step 1 when it owns only while its session lives (`step_only`, which the caller probes: dispatch's
//!   pr_twin_owner). Agent-land's row_worker and dispatch's close_row ask it of a row. A queue it cannot read exits 1.
//!
//! overlaps and owner-check read the active items once, under one shared lock.

use super::add::{self, Setting};
use super::addops::die;
use super::lists::{self, How, Sel};
use super::order::{self, Counts};
use super::reads::{locked, print, setting};
use super::{admit, admitops, items, owners};
use crate::clock;
use crate::json::{self, Value};
use agent_core::admission::Table;

/// owner-check's exit when a live item already owns what it asks about.
const OWNED: i32 = 3; // mechanism: the exit code agent-queue's callers branch on, not an operator choice

const OWNER_USAGE: &str = "usage: agent-queue owner-check [--self <slug>] [--self-file <path>] [--land-steps] [--twin] [--all] [--cause <id>] [--pr <owner>/<repo>#<N>] [--row <board>:<id>]...";
const OVERLAPS_USAGE: &str = "usage: agent-queue overlaps [--self <slug>]... <row id>...";

/// The queued items no hold keeps, as the plain listing reads them.
fn runnable(s: &Setting) -> Result<Vec<Value>, i32> {
    let env = lists::env()?;
    let sel = Sel {
        states: vec!["queued".into()],
        date: None,
        since: None,
    };
    let all = lists::snap(s, &env, &sel, &How::Plain)?;
    Ok(all
        .into_iter()
        .filter(|it| matches!(it.at("hold"), Value::Null))
        .collect())
}

/// `agent-queue mix [--json]`.
pub fn mix(args: &[String]) -> i32 {
    let json_out = match args.first().map(String::as_str) {
        None | Some("") => false,
        Some("--json") => true,
        Some(a) => return die(format!("unknown option: {a}")),
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let (rc, text) = s.glue(&["class-cfg", "--mix"]);
    let Some(cfg) = (rc == 0).then(|| json::parse(&text)).flatten() else {
        let file = add::env("AGENT_QUEUE_CLASSES").unwrap_or_else(|| {
            format!(
                "{}/.config/fleet-dispatch/classes.json",
                add::env("HOME").unwrap_or_default()
            )
        });
        return die(format!("{file} has no class list, a window_days or starve_days that is not whole days inside the window, a lag_places that is not a number of 0 or more, or a class min_live that is not a whole number of 0 or more"));
    };
    let queued = match runnable(&s) {
        Ok(v) => v,
        Err(_) => return die("the queue could not be read"),
    };
    let q = match queued_by_class(&cfg, &queued) {
        Ok(q) => q,
        Err(_) => return die("the queue could not be read"),
    };
    let started = order::window_day(&cfg, clock::now()).and_then(|since| {
        let states = ["done", "running", "review"].map(String::from);
        let files = items::files_in(&s.dir, &states, None, Some(&since));
        let heads: Vec<String> = order::CLASS_HEADS.iter().map(|k| k.to_string()).collect();
        let listed = items::heads_of(&s.dir.to_string_lossy(), &files, &heads);
        order::started_counts(&cfg, listed.iter()).ok()
    });
    let Some(started) = started else {
        return die("the started items could not be read");
    };
    let v = mix_value(&cfg, &q, &started);
    if json_out {
        println!("{}", v.to_json());
    } else {
        print(&mix_lines(&v));
    }
    0
}

/// The runnable items by class.
fn queued_by_class(cfg: &Value, queued: &[Value]) -> Result<Counts, String> {
    let ix = order::class_index(cfg.at("classes"))?;
    let mut q = Counts::new();
    for it in queued {
        *q.entry(order::class_of(it, &ix)?).or_default() += 1.0;
    }
    Ok(q)
}

/// mix's JSON: each class's share, its runnable, live and started counts, its percent of the window's
/// starts, and the classes with runnable items none of which started in starve_days.
fn mix_value(cfg: &Value, q: &Counts, s: &order::Started) -> Value {
    let total: f64 = s.window.values().sum();
    let n = |m: &Counts, k: &str| Value::Num(m.get(k).copied().unwrap_or(0.0));
    let zero = Value::Num(0.0);
    let mut starved = Vec::new();
    let classes: Vec<Value> = cfg
        .at("classes")
        .items()
        .iter()
        .map(|c| {
            let name = c.at("name").text();
            let started = s.window.get(&name).copied().unwrap_or(0.0);
            let pct = if total > 0.0 {
                Value::Num((started * 100.0 / total).round())
            } else {
                Value::Null
            };
            let (runnable, recent) = (n(q, &name), n(&s.recent, &name));
            if runnable.f() > 0.0 && recent.f() == 0.0 {
                starved.push(c.at("name").clone());
            }
            Value::obj(vec![
                ("name", c.at("name").clone()),
                ("share", c.or("share", &zero).clone()),
                (
                    "projects",
                    c.or("projects", &Value::Arr(Vec::new())).clone(),
                ),
                ("runnable", runnable),
                ("live", n(&s.live, &name)),
                ("min_live", c.or("min_live", &zero).clone()),
                ("started", Value::Num(started)),
                ("recent", recent),
                ("pct", pct),
            ])
        })
        .collect();
    Value::obj(vec![
        ("on", Value::Bool(matches!(cfg.at("on"), Value::Bool(true)))),
        (
            "window_days",
            cfg.or("window_days", &Value::Num(7.0)).clone(),
        ),
        (
            "starve_days",
            cfg.or("starve_days", &Value::Num(3.0)).clone(),
        ),
        ("classes", Value::Arr(classes)),
        ("starved", Value::Arr(starved)),
    ])
}

/// jq's `r($w)`: the text padded on the left to `w` characters, never cut.
fn r(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(s.chars().count())))
}

/// mix's text over its JSON.
fn mix_lines(v: &Value) -> Vec<String> {
    let sd = v.at("starve_days").text();
    let on = if v.at("on").truthy() { "on" } else { "off" };
    let mut out = vec![
        format!(
            "mix ({on}): items started in {}d against each class share",
            v.at("window_days").text()
        ),
        format!("class        share  started    pct  runnable  started {sd}d  live/min"),
    ];
    for c in v.at("classes").items() {
        let name: String = format!("{}          ", c.at("name").text())
            .chars()
            .take(10)
            .collect();
        let pct = match c.at("pct") {
            Value::Null => "-".to_string(),
            p => format!("{}%", p.text()),
        };
        let live = if c.at("min_live").f() > 0.0 {
            format!("{}/{}", c.at("live").text(), c.at("min_live").text())
        } else {
            c.at("live").text()
        };
        out.push(format!(
            "{name} {} {} {} {} {}  {}",
            r(&format!("{}%", c.at("share").text()), 7),
            r(&c.at("started").text(), 8),
            r(&pct, 6),
            r(&c.at("runnable").text(), 9),
            r(&c.at("recent").text(), 10),
            r(&live, 8)
        ));
    }
    let starved: Vec<String> = v.at("starved").items().iter().map(Value::text).collect();
    out.push(if starved.is_empty() {
        "starved: none".into()
    } else {
        format!(
            "starved: {} (runnable, none started in {sd}d)",
            starved.join(", ")
        )
    });
    out
}

/// `agent-queue admission [--json | --exemptions]`.
pub fn admission(args: &[String]) -> i32 {
    let json_out = match args.first().map(String::as_str) {
        None | Some("") => false,
        Some("--json") => true,
        Some("--exemptions") => {
            return match Table::load() {
                Ok(t) => {
                    print(&t.listing());
                    0
                }
                Err(e) => die(e),
            }
        }
        Some(a) => return die(format!("unknown option: {a}")),
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let Ok(queued) = runnable(&s) else {
        return die("the queue could not be read");
    };
    let Some(days) = admitops::window(&add::held_days(&s)) else {
        return die("the held-days window could not be read");
    };
    let log = std::fs::read_to_string(s.dir.join("admission.jsonl")).unwrap_or_default();
    let (b, u) = admit::counts(&log, &admit::since(days, clock::now()));
    println!(
        "{}",
        admit::admission_line(queued.len() as u64, b, u, days, json_out)
    );
    0
}

/// `agent-queue overlaps [--self <slug>]... <row id>...`: the live items that hold each row, but those
/// named by --self or AQ_OVERLAP_SELF, and those of the plan AQ_OVERLAP_PLAN names.
pub fn overlaps(args: &[String]) -> i32 {
    let mut me: Vec<String> = Vec::new();
    let mut i = 0;
    while args.get(i).map(String::as_str) == Some("--self") {
        match args.get(i + 1).filter(|v| !v.is_empty()) {
            Some(v) => me.push(v.clone()),
            None => return die(OVERLAPS_USAGE),
        }
        i += 2;
    }
    let ids: Vec<&str> = args[i..].iter().map(String::as_str).collect();
    if ids.is_empty() {
        return die(OVERLAPS_USAGE);
    }
    me.extend(add::env("AQ_OVERLAP_SELF"));
    let me: Vec<&str> = me
        .iter()
        .flat_map(|m| m.split(' '))
        .filter(|m| !m.is_empty())
        .collect();
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let items = match locked(&s, || owners::active_items(&s.dir)) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    let plan = add::env("AQ_OVERLAP_PLAN").unwrap_or_default();
    print(&owners::overlaps(&items, &me, &plan, &ids));
    0
}

/// owner-check's asks: who is asking (--self, --self-file), whether a land step owns its PR and
/// every owner prints, then each (kind, value) in the order given.
#[derive(Debug, PartialEq, Default)]
struct OwnerAsks {
    me: String,
    me_file: String,
    steps: bool,
    twin: bool,
    all: bool,
    asks: Vec<(&'static str, String)>,
}

/// `^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$`.
fn pr_ref(v: &str) -> bool {
    let Some((owner, rest)) = v.split_once('/') else {
        return false;
    };
    let Some((repo, n)) = rest.split_once('#') else {
        return false;
    };
    let word = |s: &str| !s.is_empty() && !s.chars().any(|c| c == '/' || c.is_whitespace());
    word(owner) && word(repo) && crate::ere::digits(n)
}

/// owner-check's arguments, else the refusal to print.
fn owner_asks(args: &[String]) -> Result<OwnerAsks, String> {
    let mut out = OwnerAsks::default();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--land-steps" => {
                out.steps = true;
                continue;
            }
            "--twin" => {
                out.twin = true;
                continue;
            }
            "--all" => {
                out.all = true;
                continue;
            }
            _ => {}
        }
        let Some(v) = args.next().filter(|v| !v.is_empty()) else {
            return Err(OWNER_USAGE.into());
        };
        match flag.as_str() {
            "--self" => out.me = v.clone(),
            "--self-file" => out.me_file = v.clone(),
            "--cause" => out.asks.push((
                "cause",
                format!("cause:{}", v.strip_prefix("cause:").unwrap_or(v)),
            )),
            "--pr" if pr_ref(v) => out.asks.push(("pr", v.clone())),
            "--pr" => return Err(format!("--pr takes <owner>/<repo>#<N>, not {v}")),
            "--row"
                if v.char_indices()
                    .any(|(i, c)| c == ':' && i > 0 && i + 1 < v.len()) =>
            {
                out.asks.push(("row", v.clone()))
            }
            "--row" => return Err(format!("--row takes <board>:<id>, not {v}")),
            _ => return Err(OWNER_USAGE.into()),
        }
    }
    if out.asks.is_empty() {
        return Err(OWNER_USAGE.into());
    }
    Ok(out)
}

/// `agent-queue owner-check ...`: the first ask a live item (not --self) owns prints
/// `<value>\t<slug>\t<state>\t<session>` and exits 3 (with --all every owner prints, as the module
/// says); none exits 0; a queue that cannot be read exits 1.
pub fn owner_check(args: &[String]) -> i32 {
    let q = match owner_asks(args) {
        Ok(q) => q,
        Err(why) => return die(why),
    };
    let s = match setting() {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let Ok(items) = locked(&s, || owners::active_items(&s.dir)) else {
        return 1;
    };
    match owned(&items, &q) {
        Err(e) => die(e),
        Ok(lines) if lines.is_empty() => 0,
        Ok(lines) => {
            lines.iter().for_each(|l| println!("{l}"));
            OWNED
        }
    }
}

/// owner-check's lines for `items`: the first owner of the first owned ask, or with --all each
/// owner of any ask once, PR owners ranked together (owners.rs `rank_key`), as the module says.
fn owned(items: &[owners::Item], q: &OwnerAsks) -> Result<Vec<String>, String> {
    let mut all: Vec<(&str, &owners::Item)> = Vec::new();
    for (kind, value) in &q.asks {
        let ask = owners::Ask {
            kind,
            value,
            me: &q.me,
            me_file: &q.me_file,
            steps: q.steps,
            twin: q.twin,
            ..owners::Ask::default()
        };
        let found = owners::owners(items, &ask)?;
        if !q.all {
            if let Some(it) = found.first() {
                return Ok(vec![format!(
                    "{value}\t{}\t{}\t{}",
                    it.slug, it.state, it.session
                )]);
            }
            continue;
        }
        all.extend(found.into_iter().map(|it| (value.as_str(), it)));
    }
    all.sort_by_key(|(_, it)| owners::rank_key(it));
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for (value, it) in all {
        if seen.contains(&it.slug.as_str()) {
            continue;
        }
        seen.push(&it.slug);
        let step = u8::from(it.step_only());
        let (sess, host) = (dash(&it.session), dash(&it.host));
        out.push(format!(
            "{value}\t{}\t{}\t{step}\t{sess}\t{host}",
            it.slug, it.state
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn owner_check_all_lists_each_owner_once_ranked_with_a_step_marked() {
        let it =
            |st: &str, head: &str| owners::Item::parse(st, &format!("{head}\n---\nt")).unwrap();
        let items = [
            it(
                "review",
                "slug: me\nqueued: 2026-12-13T10:00:00Z\npr: o/r#1 o/r#2",
            ),
            it(
                "review",
                "slug: a-step\nqueued: 2026-12-13T10:00:00Z\ntitle: land o/r#1\nsession: lab:s9",
            ),
            it("running", "slug: b\npr: o/r#2 o/r#1\nhost: box"),
        ];
        let q = owner_asks(&args(
            "--self me --land-steps --twin --all --pr o/r#1 --pr o/r#2",
        ))
        .unwrap();
        assert_eq!(
            owned(&items, &q).unwrap(),
            [
                "o/r#1\tb\trunning\t0\t-\tbox",
                "o/r#1\ta-step\treview\t1\tlab:s9\t-"
            ]
        );
        let first = owner_asks(&args("--self me --pr o/r#2")).unwrap();
        assert_eq!(owned(&items, &first).unwrap(), ["o/r#2\tb\trunning\t"]);
        let none = owner_asks(&args("--self a-step --land-steps --twin --all --pr o/r#1")).unwrap();
        assert_eq!(
            owned(&items, &none).unwrap(),
            ["o/r#1\tb\trunning\t0\t-\tbox"],
            "me, queued later, is no owner"
        );
    }

    #[test]
    fn owner_check_takes_its_asks_in_order_and_refuses_a_bad_one() {
        let q = owner_asks(&args(
            "--self me --cause cause:ar-1 --pr o/r#12 --row agent:ar-2",
        ))
        .unwrap();
        assert_eq!(q.me, "me");
        assert_eq!(
            q.asks,
            vec![
                ("cause", "cause:ar-1".to_string()),
                ("pr", "o/r#12".to_string()),
                ("row", "agent:ar-2".to_string())
            ]
        );
        assert_eq!(
            owner_asks(&args("--cause ar-3")).unwrap().asks[0].1,
            "cause:ar-3"
        );
        let q = owner_asks(&args(
            "--land-steps --twin --self-file f.md --pr o/r#1 --all",
        ))
        .unwrap();
        assert!(q.steps && q.twin && q.all);
        assert_eq!((q.me_file.as_str(), q.asks.len()), ("f.md", 1));
        for bad in [
            "--self me",
            "--cause",
            "--cause ",
            "--bogus x",
            "",
            "--all",
            "--pr o/r#1 --self-file",
        ] {
            assert_eq!(owner_asks(&args(bad)).unwrap_err(), OWNER_USAGE, "{bad:?}");
        }
        for pr in ["o/r", "o/r#", "o/r/x#1", "o r/x#1", "/r#1", "o/r#1x"] {
            assert!(
                owner_asks(&args(&format!("--pr {pr}")))
                    .unwrap_err()
                    .starts_with("--pr takes"),
                "{pr}"
            );
        }
        for row in [":x", "x:", "x"] {
            assert!(
                owner_asks(&args(&format!("--row {row}")))
                    .unwrap_err()
                    .starts_with("--row takes"),
                "{row}"
            );
        }
    }

    #[test]
    fn mix_counts_classes_and_names_the_starved() {
        let cfg = json::parse(
            r#"{"on":true,"window_days":7,"classes":[{"name":"red","share":40,"tags":["red"],"min_live":1},{"name":"rest","share":60,"default":true}]}"#,
        )
        .unwrap();
        let q = Counts::from([("red".to_string(), 2.0)]);
        let s = order::Started {
            window: Counts::from([("rest".to_string(), 3.0)]),
            live: Counts::from([("rest".to_string(), 1.0)]),
            recent: Counts::from([("rest".to_string(), 1.0)]),
        };
        let v = mix_value(&cfg, &q, &s);
        assert_eq!(v.at("starved").to_json(), r#"["red"]"#);
        assert_eq!(v.at("starve_days"), &Value::Num(3.0));
        assert_eq!(
            mix_lines(&v),
            vec![
                "mix (on): items started in 7d against each class share",
                "class        share  started    pct  runnable  started 3d  live/min",
                "red            40%        0     0%         2          0       0/1",
                "rest           60%        3   100%         0          1         1",
                "starved: red (runnable, none started in 3d)",
            ]
        );
        let none = mix_value(
            &cfg,
            &Counts::new(),
            &order::Started {
                window: Counts::new(),
                live: Counts::new(),
                recent: Counts::new(),
            },
        );
        assert_eq!(none.at("classes").items()[0].at("pct"), &Value::Null);
        assert_eq!(mix_lines(&none).last().unwrap(), "starved: none");
    }
}
