//! What refresh adds to the rows it probed, for its readers to join: each target's telemetry, each
//! project's place on the stage ladder, the links the release checks read ([`super::links`]) and
//! the version a project's next tag would carry.

use super::links;
use crate::json::{self, str_or_null, text, Value};
use crate::machine::Machine;
use project_map::Registry;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

/// `notes <args>`'s stdout, None when it did not run or exited non-zero; stderr dropped.
pub fn notes(args: &[&str]) -> Option<String> {
    let mut c = Command::new("notes");
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    let (code, out) = crate::code_and_out(&mut c);
    (code == 0).then_some(out)
}

/// What the registry's trackers and this machine's profile say, for one refresh.
pub struct Projects {
    pub reg: Registry,
    /// The projects this machine lists, in key order.
    pub visible: Vec<String>,
}

impl Projects {
    fn load() -> Projects {
        let reg = super::scope::registry();
        let run = |prog: &str, args: &[&str]| {
            let mut c = Command::new(prog);
            c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
            let (code, out) = crate::code_and_out(&mut c);
            (code, out.trim_end_matches('\n').to_string())
        };
        let mut machine = Machine::new(Some(crate::var("PROJECT_MACHINE_PROFILE")), &run);
        let names: Vec<String> = reg.trackers().map(|(p, _)| p.to_string()).collect();
        let visible = names
            .into_iter()
            .filter(|p| machine.sees(&reg, p))
            .collect();
        Projects { reg, visible }
    }

    /// Whether `p` is an app or a game: something with releases.
    pub fn ships(&self, p: &str) -> bool {
        matches!(
            super::scope::field(&self.reg, p, "type").as_str(),
            "app" | "game"
        )
    }
}

/// `store telemetry <target>`: [{watch, state, since, severity}] for each watch the target names,
/// state OK|TRIP|pending|paused|missing. A watch set aside as `<name>.yaml.paused` is paused on
/// purpose, not missing. severity is the manifest's, which the hub's colour reads (red only at
/// urgent), empty for a paused or missing watch.
pub fn telemetry(target: &str) -> Result<String, String> {
    let t = json::parse(target).ok_or("telemetry: the target is not JSON")?;
    let decls = agent_core::store::env_dir("WATCH_DIR", "watches");
    let state = agent_core::paths::home_state_dir("WATCH_STATE_DIR", "watch-companion");
    let rows = t.at("telemetry").items().iter().map(Value::text);
    let rows = rows.filter(|w| !w.is_empty());
    Ok(Value::Arr(rows.map(|w| watch_row(&decls, &state, &w)).collect()).to_json())
}

fn watch_row(decls: &Path, state: &Path, w: &str) -> Value {
    let read = |ext: &str| {
        let s = std::fs::read(state.join(format!("{w}.{ext}"))).unwrap_or_default();
        String::from_utf8_lossy(&s)
            .trim_end_matches('\n')
            .to_string()
    };
    let decl = decls.join(format!("{w}.yaml"));
    let (st, since, severity) = if decl.is_file() {
        let st = match read("state") {
            s if s.is_empty() => "pending".to_string(),
            s => s,
        };
        let yaml = std::fs::read(&decl).unwrap_or_default();
        let severity = String::from_utf8_lossy(&yaml)
            .lines()
            .find_map(|l| l.strip_prefix("severity:"))
            .map(|v| v.trim_start().to_string());
        let since = json::tonumber(&read("since")).unwrap_or(Value::Null);
        (st, since, severity.unwrap_or_default())
    } else if decls.join(format!("{w}.yaml.paused")).is_file() {
        ("paused".to_string(), Value::Null, String::new())
    } else {
        ("missing".to_string(), Value::Null, String::new())
    };
    Value::obj(vec![
        ("watch", text(w)),
        ("state", Value::Str(st)),
        ("since", since),
        ("severity", Value::Str(severity)),
    ])
}

/// `store facts <snapshot>`: the snapshot with every fact block added. `since` is the day the
/// release notes start (RELEASE_NOTES_SINCE), `fetched` the `<dir>@<branch> TAB ok|fail` lines of
/// the branches this refresh already fetched, so none is fetched twice.
pub fn merged(snapshot: &str, since: &str, fetched: &str) -> Result<Value, String> {
    let mut snap = json::parse(snapshot).ok_or("facts: the snapshot is not JSON")?;
    let since = crate::clock::local_epoch(&format!("{since} 00:00"))
        .ok_or_else(|| format!("facts: --since {since} is not a day"))?;
    let projects = Projects::load();
    // One read serves the stages, the links and the versions.
    let labs = notes(&["projects", "--stats", "--json"])
        .and_then(|t| json::parse(&t))
        .filter(|v| matches!(v, Value::Arr(_)));
    let ladder = notes(&["projects", "--stages"]).unwrap_or_default();
    let ladder: Vec<&str> = ladder.split_whitespace().collect();
    let stages = stage_facts(&projects, &ladder, labs.as_ref(), snap.at("rows").items());
    let labs = labs.as_ref().map(Value::items).unwrap_or_default();
    let links = links::link_facts(&projects, labs, since, fetched_map(fetched));
    for (k, v) in stages.entries().iter().chain(links.entries()) {
        snap.put(k, v.clone());
    }
    name_next_versions(&mut snap, labs);
    Ok(snap)
}

fn fetched_map(text: &str) -> HashMap<String, bool> {
    text.lines()
        .filter_map(|l| l.rsplit_once('\t'))
        .map(|(k, v)| (k.to_string(), v == "ok"))
        .collect()
}

/// The last lab of that name.
fn lab<'a>(labs: &'a [Value], name: &str) -> &'a Value {
    let named = |l: &&Value| l.at("name").as_str() == Some(name);
    labs.iter().rfind(named).unwrap_or(&Value::Null)
}

/// {ladder, stages: {project: {stage, rungs, needs}}} from the merged rows, so a subset refresh
/// still judges every project on all its channels. stage is the lab's, null when it is not on the
/// ladder; rungs are those a live channel serves (the registry's `channels` maps a channel word to
/// a rung), those of a project with no stage too; needs are the rungs from alpha to the stage that
/// none serves, for an app or a game (infra deploys by stow or Flux). A target above the stage is
/// fine: a deploy is not the app being live, so the stage never caps where it deploys. A k8s target
/// counts while it has a ready replica, so a rollout of a single replica can drop its rung for one
/// refresh.
fn stage_facts(p: &Projects, ladder: &[&str], labs: Option<&Value>, rows: &[Value]) -> Value {
    let error = |e: &str| {
        Value::obj(vec![
            ("stages", Value::Obj(Vec::new())),
            ("stages_error", text(e)),
        ])
    };
    if ladder.is_empty() {
        return error("notes projects --stages printed nothing");
    }
    let Some(labs) = labs else {
        return error("notes projects --stats --json did not answer");
    };
    let rank = |r: &str| ladder.iter().position(|l| *l == r);
    let one = Value::Num(1.0);
    let of = |proj: &String| {
        let stage = lab(labs.items(), proj).str_at("stage");
        let at = rank(stage);
        let served: Vec<&str> = rows
            .iter()
            .filter(|r| r.at("project").as_str() == Some(proj) && !r.at("implicit").truthy())
            .filter(|r| !matches!(r.at("live").at("value"), Value::Null))
            .filter(|r| r.at("live").or("ready", &one).f() > 0.0)
            .filter_map(|r| p.reg.channel_stage(r.str_at("channel")))
            .collect();
        let pick = |keep: &dyn Fn(usize, &str) -> bool| {
            let rungs = ladder.iter().enumerate().filter(|(i, r)| keep(*i, r));
            Value::Arr(rungs.map(|(_, r)| text(r)).collect())
        };
        let from = rank("alpha").unwrap_or(0);
        let needs = match at {
            Some(to) if p.ships(proj) => {
                pick(&|i, r| (from..=to).contains(&i) && !served.contains(&r))
            }
            _ => Value::Arr(Vec::new()),
        };
        let row = Value::obj(vec![
            ("stage", str_or_null(if at.is_some() { stage } else { "" })),
            ("rungs", pick(&|_, r| served.contains(&r))),
            ("needs", needs),
        ]);
        (proj.clone(), row)
    };
    Value::obj(vec![
        (
            "ladder",
            Value::Arr(ladder.iter().map(|r| text(r)).collect()),
        ),
        ("stages", Value::Obj(p.visible.iter().map(of).collect())),
    ])
}

/// Each release with commits ahead of its last tag names the version its next tag would carry: its
/// lab's, null when notes did not give one.
fn name_next_versions(snap: &mut Value, labs: &[Value]) {
    let mut releases = snap.at("releases").clone();
    let Value::Obj(all) = &mut releases else {
        return;
    };
    for (proj, rel) in all {
        let mut ahead = rel.at("ahead").clone();
        if matches!(ahead.at("head"), Value::Null) {
            continue;
        }
        ahead.put("version", lab(labs, proj).at("version").clone());
        rel.put("ahead", ahead);
    }
    snap.put("releases", releases);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn projects(map: &str) -> Projects {
        let reg = Registry::parse(map).unwrap();
        let visible = reg.trackers().map(|(p, _)| p.to_string()).collect();
        Projects { reg, visible }
    }

    const LADDER: [&str; 5] = ["idea", "poc", "alpha", "beta", "prod"];

    #[test]
    fn a_stage_needs_each_rung_no_live_channel_serves() {
        let p = projects(
            r#"{"channels": {"internal": "alpha", "beta": "beta", "prod": "prod"},
                "trackers": {"app": {"type": "app"}, "lib": {"type": "tool"}, "new": {"type": "app"}}}"#,
        );
        let labs = v(
            r#"[{"name": "app", "stage": "prod"}, {"name": "lib", "stage": "prod"}, {"name": "new", "stage": "odd"}]"#,
        );
        let rows = v(r#"[
            {"project": "app", "channel": "prod", "live": {"value": "v1"}},
            {"project": "app", "channel": "internal", "live": {"value": "v1", "ready": 0}},
            {"project": "app", "channel": "beta", "live": {"value": null}},
            {"project": "app", "channel": "release", "implicit": true, "live": {"value": "v1"}}]"#);
        let got = stage_facts(&p, &LADDER, Some(&labs), rows.items());
        assert_eq!(
            got.at("stages").to_json(),
            r#"{"app":{"stage":"prod","rungs":["prod"],"needs":["alpha","beta"]},"lib":{"stage":"prod","rungs":[],"needs":[]},"new":{"stage":null,"rungs":[],"needs":[]}}"#
        );
    }

    #[test]
    fn an_unread_ladder_or_lab_list_is_an_error_and_no_stage() {
        let p = projects(r#"{"trackers": {"app": {"type": "app"}}}"#);
        let labs = v("[]");
        let none = stage_facts(&p, &[], Some(&labs), &[]);
        assert_eq!(
            none.str_at("stages_error"),
            "notes projects --stages printed nothing"
        );
        let none = stage_facts(&p, &LADDER, None, &[]);
        assert_eq!(
            none.to_json(),
            r#"{"stages":{},"stages_error":"notes projects --stats --json did not answer"}"#
        );
    }

    #[test]
    fn only_a_release_with_a_head_ahead_names_its_next_version() {
        let mut snap = v(
            r#"{"releases": {"a": {"ahead": {"head": "abc"}}, "b": {"ahead": {"head": null}}, "c": {"ahead": null}, "d": {"ahead": {"head": "def"}}}}"#,
        );
        name_next_versions(&mut snap, v(r#"[{"name": "a", "version": "v2"}]"#).items());
        assert_eq!(
            snap.to_json(),
            r#"{"releases":{"a":{"ahead":{"head":"abc","version":"v2"}},"b":{"ahead":{"head":null}},"c":{"ahead":null},"d":{"ahead":{"head":"def","version":null}}}}"#
        );
    }

    #[test]
    fn a_fetched_line_is_its_dir_and_branch_then_the_verdict() {
        let m = fetched_map("/a b@main\tok\n/c@dev\tfail\n");
        assert_eq!(m.get("/a b@main"), Some(&true));
        assert_eq!(m.get("/c@dev"), Some(&false));
        assert_eq!(m.len(), 2);
    }
}
