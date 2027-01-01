//! `hub releases`: the Releases tab's read, the stores' disagreements, and one app's releases in
//! numbers (`hub_core::release_page::report`), for a reader with no board.

use hub_core::builds::{Builds, Join, Paths, Run};
use hub_core::display::Shown;
use hub_core::queue::Item;
use hub_core::release_page::{records, report};
use hub_core::releases::{App, Releases, Snapshot};
use hub_core::session_actions::System;

use crate::{die, USAGE};

/// Each form's exit code; 1 when a source could not be read.
pub(crate) fn run(args: Vec<String>) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--json"] => tab(),
        ["check"] => check(),
        ["page", app, version, "--json"] => page(app, version),
        ["versions", app] => versions(app, false),
        ["versions", app, "--json"] => versions(app, true),
        _ => die(USAGE),
    }
}

/// The runs ledger joined to `items` and `snapshot`, its errors said on `r`.
fn runs_onto(
    r: &mut Releases,
    paths: &Paths,
    snapshot: Result<Snapshot, String>,
    items: &[Item],
) -> Builds {
    let join = Join { snapshot, items };
    let b = hub_core::builds::read(paths, Some(join), hub_core::jobs::now());
    r.errors.extend(
        b.errors
            .iter()
            .map(|e| Shown::note(&format!("build runs: {}", e.full()))),
    );
    b
}

/// `hub releases --json`: the Releases tab's read, joined to the queue.
fn tab() -> i32 {
    let (items, queue_error) = hub_core::actions::queue_items();
    // One release-state read for the releases and the runs' join.
    let snapshot = hub_core::releases::snapshot(&System);
    let mut r = hub_core::releases::from(&snapshot, &items);
    let groups = r.check_groups();
    r.with_checks(&hub_core::app_status::badges(
        &System,
        &groups,
        hub_core::jobs::now(),
    ));
    let b = runs_onto(&mut r, &Paths::from_env(), snapshot, &items);
    r.with_builds(&b.rows);
    r.errors.extend(queue_error.map(|e| Shown::note(&e)));
    match serde_json::to_string(&r) {
        Ok(s) => println!("{s}"),
        Err(e) => die(&format!("hub releases --json: {e}")),
    }
    i32::from(!r.errors.is_empty())
}

/// `hub releases check`: one line per place the stores disagree; 1 when it prints one.
fn check() -> i32 {
    let (problems, errors) = hub_core::release_graph::audit(&System, hub_core::jobs::now());
    for p in &problems {
        println!("{p}");
    }
    for e in &errors {
        eprintln!("hub releases check: {e}");
    }
    i32::from(!problems.is_empty() || !errors.is_empty())
}

/// The releases and `app`'s own release runs, which are all a report reads (each cut looks its runs
/// up in the list), with the job archive's place. No queue: a report names no row.
fn read(app: &str) -> (Releases, Vec<Run>, Paths) {
    let snapshot = hub_core::releases::snapshot(&System);
    let mut r = hub_core::releases::from(&snapshot, &[]);
    let paths = Paths::from_env();
    let mut runs = runs_onto(&mut r, &paths, snapshot, &[]).rows;
    runs.retain(|x| x.release.as_ref().is_some_and(|x| x.project == app));
    (r, runs, paths)
}

/// The app named, or the end of the run, saying why there is none.
fn named<'a>(r: &'a Releases, app: &str) -> &'a App {
    r.apps.iter().find(|a| a.project == app).unwrap_or_else(|| {
        said(r);
        die(&format!("hub releases: no such app: {app}"))
    })
}

fn said(r: &Releases) {
    for e in &r.errors {
        eprintln!("hub releases: {}", e.full());
    }
}

/// `hub releases page APP VERSION --json`.
fn page(app: &str, version: &str) -> i32 {
    let (r, runs, paths) = read(app);
    let a = named(&r, app);
    let keys = report::keys(a, &runs, &[version.to_string()]);
    let records = records(&paths.jobs, &keys);
    let Some(release) = report::report(a, &runs, &records, version) else {
        said(&r);
        die(&format!(
            "hub releases: {app} has no cut of version {version}"
        ))
    };
    println!(
        "{}",
        serde_json::json!({ "errors": r.errors, "release": release })
    );
    i32::from(!r.errors.is_empty())
}

/// `hub releases versions APP [--json]`.
fn versions(app: &str, json: bool) -> i32 {
    let (r, runs, paths) = read(app);
    let a = named(&r, app);
    let all = report::versions(a, &runs);
    let records = records(&paths.jobs, &report::keys(a, &runs, &all));
    let rows = report::table(a, &runs, &records, &all);
    if json {
        println!(
            "{}",
            serde_json::json!({ "errors": r.errors, "versions": rows })
        );
    } else {
        print!("{}", report::text(&rows));
        said(&r);
    }
    i32::from(!r.errors.is_empty())
}
