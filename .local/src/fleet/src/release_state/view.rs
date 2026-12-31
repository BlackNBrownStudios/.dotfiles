//! `show` and `check`: the snapshot refresh wrote, as a table and as the lines that fail the
//! `release-drift` watch. Neither probes anything.

use super::verbs::{die, usage};
use crate::columns::aligned;
use fleet_base::call::emit;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

/// show's order: broken first, then what needs attention, then green. A status not here goes last.
const RANK: [&str; 6] = [
    "drift",
    "unknown",
    "floating",
    "ok",
    "released",
    "unreleased",
];

const HEAD: [&str; 8] = [
    "PROJECT",
    "CHANNEL",
    "PINNED",
    "LIVE",
    "STATUS",
    "PREV",
    "LAST DEPLOY",
    "TELEMETRY",
];

/// `$RELEASE_STATE_DIR/state.json`, else the releases store's.
fn state_file() -> PathBuf {
    agent_core::store::env_dir("RELEASE_STATE_DIR", "releases").join("state.json")
}

/// The snapshot, None when the file is not one: a JSON object with rows.
fn read_snapshot(file: &std::path::Path) -> Option<Value> {
    let snap = json::parse(&std::fs::read_to_string(file).ok()?)?;
    matches!(snap.at("rows"), Value::Arr(_)).then_some(snap)
}

/// `show [--json] [project]`: the snapshot, exceptions first.
pub fn show(args: &[String]) -> i32 {
    let (mut json, mut proj) = (false, "");
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "-h" | "--help" => return usage(0),
            o if o.starts_with('-') => return die(&format!("unknown option: {o}")),
            p => proj = p,
        }
    }
    match snapshot(proj) {
        Ok(snap) if json => emit(snap.to_pretty()),
        Ok(snap) => table(&snap, clock::now_f64()).iter().for_each(emit),
        Err(msg) => return die(&msg),
    }
    0
}

/// The snapshot, its rows cut to `proj` unless that is empty; Err is the refusal `show` dies with.
pub(super) fn snapshot(proj: &str) -> Result<Value, String> {
    let file = state_file();
    if !file.is_file() {
        return Err("no snapshot yet; run: release-state refresh".into());
    }
    let Some(mut snap) = read_snapshot(&file) else {
        return Err(format!("cannot read the snapshot at {}", file.display()));
    };
    if !proj.is_empty() {
        let rows = snap.at("rows").items().iter();
        let own = rows.filter(|r| r.at("project").as_str() == Some(proj));
        let own = Value::Arr(own.cloned().collect());
        snap.put("rows", own);
    }
    Ok(snap)
}

/// Whole minutes from `since` to `now`.
fn minutes(now: f64, since: f64) -> i64 {
    ((now - since) / 60.0).floor() as i64
}

/// When the snapshot was written, then one aligned line per row.
fn table(snap: &Value, now: f64) -> Vec<String> {
    let mut rows: Vec<&Value> = snap.at("rows").items().iter().collect();
    let rank = |r: &Value| {
        let s = r.str_at("status");
        RANK.iter().position(|k| *k == s).unwrap_or(RANK.len())
    };
    rows.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| json::cmp(a.at("project"), b.at("project")))
            .then_with(|| json::cmp(a.at("id"), b.at("id")))
    });
    let mut cells = vec![HEAD.map(String::from).to_vec()];
    cells.extend(rows.into_iter().map(row_cells));
    let mut out = vec![format!(
        "refreshed {} ({}m ago)",
        snap.at("generated_at").text(),
        minutes(now, snap.at("generated_epoch").f())
    )];
    out.extend(aligned(&cells));
    out
}

fn row_cells(r: &Value) -> Vec<String> {
    let mut channel = r.at("channel").text();
    if !r.at("implicit").truthy() {
        channel = format!("{channel} {}", r.at("id").text());
    }
    let (prev, last) = deploy_cells(r);
    [
        r.at("project").text(),
        channel,
        side(r.at("pinned"), "not recorded"),
        side(r.at("live"), "none declared"),
        r.at("status").text(),
        prev,
        last,
        telemetry_cell(r.at("telemetry").items()),
    ]
    .map(|c| json::tsv_escape(&c))
    .to_vec()
}

/// A pin or a live value, or why there is none: a channel moved by hand, a release or a pin nothing
/// recorded yet, a side nothing probes (`none`), a read that failed.
fn side(x: &Value, none: &str) -> String {
    let v = x.at("value");
    if v.truthy() {
        return v.text();
    }
    let why = match (x.str_at("source"), x.str_at("error")) {
        ("manual", _) => "manual",
        (_, "no release tag") => "not recorded",
        ("none", _) => none,
        _ => "not read",
    };
    why.into()
}

/// PREV and LAST DEPLOY.
fn deploy_cells(r: &Value) -> (String, String) {
    let d = r.at("deploys");
    if d.at("error").truthy() {
        return ("not read".into(), "not read".into());
    }
    let none = if r.at("pinned").str_at("source") == "manual" {
        "manual"
    } else if matches!(d.str_at("source"), "" | "none") {
        "none declared"
    } else {
        "not recorded"
    };
    let prev = d.at("prev");
    let prev = if prev.truthy() {
        prev.text()
    } else {
        none.into()
    };
    let last = match d.at("last") {
        Value::Null => none.into(),
        l => {
            let at = clock::local_md_hm(l.at("at").f() as i64);
            format!("{at} {}", l.at("state").text())
        }
    };
    (prev, last)
}

/// How many of the declared watches read OK.
fn telemetry_cell(watches: &[Value]) -> String {
    if watches.is_empty() {
        return "none declared".into();
    }
    let ok = watches.iter().filter(|w| w.str_at("state") == "OK").count();
    format!("{ok}/{}", watches.len())
}

/// `check [--grace MIN] [--max-age MIN]`: exit 1 with a line for each fault, else `ok`.
pub fn check(args: &[String]) -> i32 {
    let (mut grace, mut max_age) = (30.0, 60.0);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let into = match a.as_str() {
            "--grace" => &mut grace,
            "--max-age" => &mut max_age,
            "-h" | "--help" => return usage(0),
            _ => return die(&format!("unknown option: {a}")),
        };
        match it.next().and_then(|v| v.parse::<f64>().ok()) {
            Some(n) if n.is_finite() => *into = n,
            _ => return die(&format!("{a} takes a number of minutes")),
        }
    }
    let file = state_file();
    if !file.is_file() {
        emit(format!("STALE no snapshot at {}", file.display()));
        return 1;
    }
    // A file that is not a snapshot shows no drift, so it must not read as none.
    let Some(snap) = read_snapshot(&file) else {
        emit(format!(
            "STALE cannot read the snapshot at {}",
            file.display()
        ));
        return 1;
    };
    let out = faults(&snap, clock::now_f64(), grace, max_age);
    if out.is_empty() {
        emit("ok");
        return 0;
    }
    out.iter().for_each(emit);
    1
}

/// Every line check fails on: an old snapshot, then each row's, then each hand-cut tag.
fn faults(snap: &Value, now: f64, grace: f64, max_age: f64) -> Vec<String> {
    let mut out = Vec::new();
    let written = snap.at("generated_epoch").f();
    if now - written > max_age * 60.0 {
        out.push(format!(
            "STALE snapshot is {}m old (max {max_age}m)",
            minutes(now, written)
        ));
    }
    let rows = snap.at("rows").items().iter();
    // A legacy row (history from before the project's line starts) never trips a check.
    out.extend(
        rows.filter(|r| r.str_at("provenance") != "legacy")
            .filter_map(|r| row_fault(r, now, grace)),
    );
    for (proj, rel) in snap.at("releases").entries() {
        out.extend(hand_tags(proj, rel.at("tags").items()));
    }
    out
}

/// A row's fault. Its status is one word, so it has at most one.
fn row_fault(r: &Value, now: f64, grace: f64) -> Option<String> {
    let name = format!("{} {}", r.at("project").text(), r.at("id").text());
    let (pin, live) = (r.at("pinned"), r.at("live"));
    match r.str_at("status") {
        "drift" => {
            let since = r.at("drift_since").as_f64()?;
            if now - since <= grace * 60.0 {
                return None;
            }
            let side = |x: &Value| match x.at("build") {
                b if b.truthy() => format!("{} build {}", x.at("value").text(), b.text()),
                _ => x.at("value").text(),
            };
            Some(format!(
                "DRIFT {name}: pinned {} live {} for {}m",
                side(pin),
                side(live),
                minutes(now, since)
            ))
        }
        "floating" if r.str_at("channel") == "prod" => {
            Some(format!("FLOATING {name}: prod runs an unpinned image"))
        }
        // Not made by the flow: a channel whose recorded pin is a version a person put there. Only a
        // settled row with a version pinned pages: a drifting one has its DRIFT line (its live may
        // only lag a fresh upload), a sha or `latest` names no release, and one with nothing recorded
        // yet is the workflow still writing. The implicit release row is its newest tag, named below.
        "ok" | "released"
            if r.str_at("provenance") == "outside"
                && !r.at("implicit").truthy()
                && has_version(pin.str_at("value")) =>
        {
            let live = match live.at("value") {
                v if v.truthy() => v.text(),
                _ => "?".into(),
            };
            Some(format!(
                "OUTSIDE {name}: pinned {} live {live} was not released by the flow",
                pin.str_at("value")
            ))
        }
        _ => None,
    }
}

/// Whether `s` holds an x.y.z anywhere.
fn has_version(s: &str) -> bool {
    fleet_base::ere::Ere::new("[0-9]+[.][0-9]+[.][0-9]+").is_match(s)
}

/// A tag cut by hand after the line started: one listed (newest first) before the line's newest flow
/// tag. A later flow cut makes it history: it stays outside on the Releases tab and stops paging, so
/// a tag the ruleset forbids moving does not page for ever.
fn hand_tags<'a>(proj: &'a str, tags: &'a [Value]) -> impl Iterator<Item = String> + 'a {
    tags.iter()
        .take_while(|t| t.str_at("provenance") != "flow")
        .filter(|t| t.str_at("provenance") == "outside")
        .map(move |t| {
            let who = match t.at("tagger") {
                w if w.truthy() => w.text(),
                _ => "someone".into(),
            };
            let tag = t.at("tag").text();
            format!("OUTSIDE {proj} tag {tag}: tagged by {who}, not by the cut workflow")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_800_000_000.0;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_blank_side_says_why() {
        let cell = |s: &str| side(&v(s), "none declared");
        assert_eq!(cell(r#"{"value": "v1", "source": "none"}"#), "v1");
        assert_eq!(
            cell(r#"{"value": null, "source": "none"}"#),
            "none declared"
        );
        assert_eq!(cell(r#"{"source": "manual"}"#), "manual");
        assert_eq!(
            cell(r#"{"source": "none", "error": "no release tag"}"#),
            "not recorded"
        );
        assert_eq!(cell(r#"{"source": "k8s", "error": "x"}"#), "not read");
    }

    #[test]
    fn deploys_say_unread_undeclared_or_unrecorded() {
        let cells = |s: &str| deploy_cells(&v(s));
        let both = |s: &str| (s.to_string(), s.to_string());
        assert_eq!(cells(r#"{"deploys": {"error": "x"}}"#), both("not read"));
        assert_eq!(
            cells(r#"{"deploys": {"source": "none"}}"#),
            both("none declared")
        );
        assert_eq!(
            cells(r#"{"deploys": {"source": "a/b"}}"#),
            both("not recorded")
        );
        assert_eq!(
            cells(r#"{"pinned": {"source": "manual"}, "deploys": {"source": "a/b"}}"#),
            both("manual")
        );
        let (prev, last) = cells(
            r#"{"deploys": {"source": "a/b", "prev": "v1", "last": {"at": 1800000000, "state": "ok"}}}"#,
        );
        assert_eq!(prev, "v1");
        assert_eq!(last, format!("{} ok", clock::local_md_hm(NOW as i64)));
    }

    #[test]
    fn the_table_lists_drift_first_then_by_project_and_id() {
        let row = |p: &str, id: &str, st: &str| {
            format!(r#"{{"project": "{p}", "id": "{id}", "channel": "prod", "status": "{st}"}}"#)
        };
        let rows = [
            row("a", "a2", "ok"),
            row("z", "z1", "drift"),
            row("a", "a1", "ok"),
            row("b", "b1", "odd"),
        ];
        let snap = v(&format!(
            r#"{{"generated_at": "T", "generated_epoch": {}, "rows": [{}]}}"#,
            NOW - 150.0,
            rows.join(",")
        ));
        let out = table(&snap, NOW);
        assert_eq!(out[0], "refreshed T (2m ago)");
        assert!(out[1].starts_with("PROJECT  CHANNEL  "));
        let ids: Vec<&str> = out[2..]
            .iter()
            .map(|l| l.split_whitespace().nth(2).unwrap())
            .collect();
        assert_eq!(ids, ["z1", "a1", "a2", "b1"]);
    }

    fn snap(row: &str) -> Value {
        v(&format!(
            r#"{{"generated_epoch": {NOW}, "rows": [{{"project": "p", "id": "i", {row}}}]}}"#
        ))
    }

    #[test]
    fn a_drift_is_named_past_grace_and_never_a_legacy_one() {
        let drift = |since: f64, prov: &str| {
            snap(&format!(
                r#""status": "drift", "drift_since": {}, "provenance": "{prov}",
                   "pinned": {{"value": "v2", "build": 7}}, "live": {{"value": "v1"}}"#,
                NOW - since
            ))
        };
        assert_eq!(
            faults(&drift(1801.0, "flow"), NOW, 30.0, 60.0),
            ["DRIFT p i: pinned v2 build 7 live v1 for 30m"]
        );
        // NEGATIVE CONTROL: inside grace, and past it on a legacy row
        assert!(faults(&drift(1800.0, "flow"), NOW, 30.0, 60.0).is_empty());
        assert!(faults(&drift(9000.0, "legacy"), NOW, 30.0, 60.0).is_empty());
    }

    #[test]
    fn floating_fails_on_prod_only() {
        let row = |ch: &str| snap(&format!(r#""status": "floating", "channel": "{ch}""#));
        assert_eq!(faults(&row("prod"), NOW, 30.0, 60.0).len(), 1);
        assert!(faults(&row("beta"), NOW, 30.0, 60.0).is_empty());
    }

    #[test]
    fn an_outside_row_pages_once_settled_on_a_version() {
        let row = |st: &str, pin: &str, implicit: bool| {
            snap(&format!(
                r#""status": "{st}", "provenance": "outside", "implicit": {implicit},
                   "pinned": {{"value": "{pin}"}}, "live": {{"value": null}}"#
            ))
        };
        assert_eq!(
            faults(&row("released", "v1.2.3", false), NOW, 30.0, 60.0),
            ["OUTSIDE p i: pinned v1.2.3 live ? was not released by the flow"]
        );
        // NEGATIVE CONTROL: a sha pin, the implicit row, a row not settled
        for quiet in [
            row("ok", "abc1234", false),
            row("ok", "v1.2.3", true),
            row("unknown", "v1.2.3", false),
        ] {
            assert!(faults(&quiet, NOW, 30.0, 60.0).is_empty());
        }
    }

    #[test]
    fn a_hand_tag_pages_until_a_flow_tag_follows_it() {
        let tag = |t: &str, p: &str| format!(r#"{{"tag": "{t}", "provenance": "{p}"}}"#);
        let of = |tags: &[String]| {
            let s = format!(
                r#"{{"generated_epoch": {NOW}, "rows": [], "releases": {{"p": {{"tags": [{}]}}}}}}"#,
                tags.join(",")
            );
            faults(&v(&s), NOW, 30.0, 60.0)
        };
        assert_eq!(
            of(&[
                tag("v3", "outside"),
                tag("v2", "flow"),
                tag("v1", "outside")
            ]),
            ["OUTSIDE p tag v3: tagged by someone, not by the cut workflow"]
        );
        assert_eq!(of(&[tag("v2", "outside"), tag("v1", "legacy")]).len(), 1);
        assert!(of(&[tag("v3", "flow"), tag("v2", "outside")]).is_empty());
    }

    #[test]
    fn an_old_snapshot_is_stale_and_one_with_no_date_too() {
        let old = v(&format!(
            r#"{{"generated_epoch": {}, "rows": []}}"#,
            NOW - 7200.0
        ));
        assert_eq!(
            faults(&old, NOW, 30.0, 60.0),
            ["STALE snapshot is 120m old (max 60m)"]
        );
        assert!(faults(&old, NOW, 30.0, 120.0).is_empty());
        assert_eq!(faults(&v(r#"{"rows": []}"#), NOW, 30.0, 60.0).len(), 1);
    }
}
