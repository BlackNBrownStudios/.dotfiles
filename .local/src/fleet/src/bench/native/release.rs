//! The release link of `fleet-bench chain` over `notes projects --stats --json`
//! (`.local/src/docs/stages.md`, "Versions"): release_overdue and version_tag_drift for
//! `store chain-counts`, and the projects behind them for `store chain-notes`.
//!
//! Overdue is a project a day past the date its version was due, so a pass had all day to cut it:
//!
//! - `target`: its human target (`target_on`) is past with the targeted version uncut, whoever owns
//!   its version (a cut moves the `Target:` line off the sheet);
//! - `cadence`: else its own sheet counter owns its version, past the cadence due date;
//! - `tag`: else a prod-stage app (registry `type`) its tag owns, past that date: done rows waited out
//!   the prod cadence and no tag shipped them, which only a release cut fixes. A tag at or above the
//!   open version is shipped with its roll pending, so it does not count. Games are left out: they
//!   ship on playtest and store windows, not the prod cadence.
//!
//! `.release.due` already means done rows waited out the cadence. Drift is a project a vX.Y.Z tag owns
//! whose sheet is neither that tag (the roll is pending) nor a next open version above it
//! ([`tags::version_next_ok`], what wave-roll may open). A game its parent versions counts in neither
//! unless it has a target, as the parent is the one cut; nor does a project whose tags cannot be read
//! here ([`Owner::Unread`]). A profile with `automation = false` counts in neither, target or not.

use super::conf;
use super::io::{self, Cache};
use crate::bench::chain::release_lines;
use crate::call::Call;
use crate::clock;
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::release_state::version::{self, Owner};
use crate::release_state::{prov, scope, tags};
use project_map::Registry;

/// The projects rollup, each array the read printed; None when it cannot be read or prints none.
pub(super) fn rollup(cache: &Cache) -> Option<Vec<Value>> {
    let (rc, out) = cache.read(&io::words(&conf::get("BENCH_PROJECTS_CMD")));
    if rc != 0 {
        return None;
    }
    let mut kept = json::slurp(&out, "the projects").ok()?;
    kept.retain(|v| matches!(v, Value::Arr(_)));
    (!kept.is_empty()).then_some(kept)
}

/// `{overdue: [{project, version, due_on, by}], drift: [{project, sheet, tag}]}` at `now`; None when
/// the rollup cannot be read.
fn read(now: i64, cache: &Cache) -> Option<Value> {
    let rows = rollup(cache)?;
    let rows: Vec<&Value> = rows.iter().flat_map(|a| a.items()).collect();
    let today = clock::local_day(now);
    Some(kpis(&today, &rows, &scope::registry(), &prov::cut_rows()))
}

/// The two count lines, `?` when the rollup cannot be read.
pub(super) fn count_lines(now: i64, cache: &Cache) -> String {
    match read(now, cache) {
        Some(rel) => release_lines(&rel).join("\n") + "\n",
        None => "release_overdue=?\nversion_tag_drift=?\n".into(),
    }
}

/// What `store chain-notes` names of the release link, over the cache `--read-cache` names. A read
/// that fails names nothing: the counts above it read `?`.
pub fn release_notes(c: &Call) -> Option<Value> {
    read(io::now(), &super::ops::cache(c).ok()?)
}

fn kpis(today: &str, rows: &[&Value], reg: &Registry, cuts: &Value) -> Value {
    let (mut overdue, mut drift) = (Vec::new(), Vec::new());
    let release = Ere::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$");
    let s = |v: &str| Value::Str(v.into());
    for row in rows {
        if row.at("automation") == &Value::Bool(false) {
            continue;
        }
        let name = row.at("name").text();
        let project = format!("{}/{name}", row.at("profile").text());
        let ver = json::or_dash(row.at("version"));
        let parent = match row.at("version_parent") {
            p if p.truthy() => p.text(),
            _ => String::new(),
        };
        let shipped = version::shipped(reg, &name);
        let owner = version::owner(reg, cuts, &name, &shipped, &parent);
        if let Some((by, version, due_on)) = due(row, &ver, &shipped, owner, reg) {
            if due_on.as_str() < today {
                overdue.push(Value::obj(vec![
                    ("project", s(&project)),
                    ("version", s(&version)),
                    ("due_on", s(&due_on)),
                    ("by", s(by)),
                ]));
            }
        }
        if owner == Owner::Tag
            && release.is_match(&shipped)
            && ver != shipped
            && !tags::version_next_ok(&shipped, &ver)
        {
            drift.push(Value::obj(vec![
                ("project", s(&project)),
                ("sheet", s(&ver)),
                ("tag", s(&shipped)),
            ]));
        }
    }
    Value::obj(vec![
        ("overdue", Value::Arr(overdue)),
        ("drift", Value::Arr(drift)),
    ])
}

/// What dates a project's next version: (by, the version, its day); None when nothing does.
fn due(
    row: &Value,
    ver: &str,
    shipped: &str,
    owner: Owner,
    reg: &Registry,
) -> Option<(&'static str, String, String)> {
    let target = row.at("target_on");
    if target.truthy() {
        let version = json::or_dash(row.at("target_version"));
        return Some(("target", version, target.text()));
    }
    let rel = row.at("release");
    let on = rel.at("due_on");
    if !rel.at("due").truthy() || !on.truthy() {
        return None;
    }
    let app = || scope::field(reg, &row.at("name").text(), "type") == "app";
    let by = match owner {
        Owner::Sheet => "cadence",
        Owner::Tag
            if row.at("stage").as_str() == Some("prod")
                && app()
                && !tags::version_ge(shipped, ver) =>
        {
            "tag"
        }
        _ => return None,
    };
    Some((by, ver.to_string(), on.text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-12-22";
    const PAST: &str = "2026-12-21";

    /// The two lists over `rows`, each entry its fields joined: `shop` is a tagged app at v1.2.3,
    /// `duel` a tagged game at v1.2.3, `far` a project release-cut cuts with no checkout here.
    fn run(rows: &str) -> (Vec<String>, Vec<String>) {
        let s = crate::test_util::Scratch::new("release-link");
        for d in ["shop", "duel"] {
            let r = s.0.join(d);
            std::fs::create_dir_all(&r).unwrap();
            let r = r.to_str().unwrap();
            for args in [
                &["init", "-q"][..],
                &[
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "user.name=t",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "a",
                ],
                &["tag", "v1.2.3"],
            ] {
                assert!(tags::git(r, args).0, "git {args:?}");
            }
        }
        let p = s.0.display();
        let reg = Registry::parse(&format!(
            r#"{{"paths": {{"{p}/shop": "shop", "{p}/duel": "duel", "{p}/far": "far"}},
                "trackers": {{"shop": {{"type": "app"}}, "duel": {{"type": "game"}}}}}}"#
        ))
        .unwrap();
        let cuts = json::parse(r#"{"far": {}}"#).unwrap();
        let rows = json::parse(rows).unwrap();
        let rel = kpis(TODAY, &rows.items().iter().collect::<Vec<_>>(), &reg, &cuts);
        let list = |k: &str| {
            let line = |v: &Value| {
                let cells: Vec<String> = v.entries().iter().map(|(_, x)| x.text()).collect();
                cells.join(" ")
            };
            rel.at(k).items().iter().map(line).collect()
        };
        (list("overdue"), list("drift"))
    }

    /// One project's row, due on `on` by its cadence, with `more` fields.
    fn row(name: &str, ver: &str, on: &str, more: &str) -> String {
        format!(
            r#"[{{"profile": "p", "name": "{name}", "version": "{ver}", "release": {{"due": true, "due_on": "{on}"}}{more}}}]"#
        )
    }

    #[test]
    fn a_sheet_counter_a_day_past_its_cadence_is_overdue() {
        let sheet = |on, more| run(&row("notes", "v0.3.0", on, more)).0;
        assert_eq!(sheet(PAST, ""), ["p/notes v0.3.0 2026-12-21 cadence"]);
        // NEGATIVE CONTROL: due today, automation off, its parent's version, nothing due
        assert!(sheet(TODAY, "").is_empty());
        assert!(sheet(PAST, r#", "automation": false"#).is_empty());
        assert!(sheet(PAST, r#", "version_parent": "core""#).is_empty());
        let idle = r#"[{"profile": "p", "name": "notes", "version": "v0.3.0", "release": {"due": false, "due_on": "2026-12-01"}}]"#;
        assert!(run(idle).0.is_empty());
        // its tags cannot be read here, so the sheet is not taken to own it
        assert!(run(&row("far", "v0.3.0", PAST, "")).0.is_empty());
    }

    #[test]
    fn a_human_target_dates_the_version_whoever_owns_it() {
        let on = |d: &str| format!(r#", "target_version": "v1.3.0", "target_on": "{d}""#);
        for name in ["notes", "shop", "far"] {
            let got = run(&row(name, "v1.2.4", PAST, &on(PAST))).0;
            assert_eq!(got, [format!("p/{name} v1.3.0 2026-12-21 target")]);
        }
        // NEGATIVE CONTROL: a target still ahead quiets a due cadence
        assert!(run(&row("notes", "v1.2.4", PAST, &on(TODAY))).0.is_empty());
    }

    #[test]
    fn a_prod_app_its_tag_owns_is_overdue_untagged() {
        let prod = r#", "stage": "prod""#;
        let got = run(&row("shop", "v1.2.4", PAST, prod)).0;
        assert_eq!(got, ["p/shop v1.2.4 2026-12-21 tag"]);
        // NEGATIVE CONTROL: another stage, a game, a tag that already ships the open version
        for (name, ver, more) in [
            ("shop", "v1.2.4", r#", "stage": "beta""#),
            ("duel", "v1.2.4", prod),
            ("shop", "v1.2.3", prod),
        ] {
            assert!(
                run(&row(name, ver, PAST, more)).0.is_empty(),
                "{name} {ver}"
            );
        }
    }

    #[test]
    fn drift_is_a_sheet_neither_at_its_tag_nor_next_above_it() {
        let drift = |name, ver| run(&row(name, ver, TODAY, "")).1;
        assert_eq!(drift("shop", "v1.2.2"), ["p/shop v1.2.2 v1.2.3"]);
        assert_eq!(drift("duel", "v1.5.0"), ["p/duel v1.5.0 v1.2.3"]);
        // NEGATIVE CONTROL: the roll pending, a next version, a project with no tag
        for ver in ["v1.2.3", "v1.2.4", "v1.3.0", "v2.0.0"] {
            assert!(drift("shop", ver).is_empty(), "{ver}");
        }
        assert!(drift("notes", "v9.0.0").is_empty());
    }
}
